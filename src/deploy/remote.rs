//! One SSH exec channel keeps the directory lock and batches Linux utilities.
//! File names are data on stdin, never shell source. Each request is a verb
//! followed by newline-delimited paths and a blank line.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use rayon::prelude::*;
use russh::{ChannelStream, client};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream};
use tokio::time::timeout;

use super::{Algorithm, Error, IO_TIMEOUT, Item, Notify, Progress, ssh::HostVerifier};
use crate::workers;

const COMMAND: &str = r#"
export LC_ALL=C
unset CDPATH
fail() { printf 'ERROR %s\n' "$1"; exit 1; }
for tool in stat flock; do
    command -v "$tool" >/dev/null || fail "Missing command: $tool"
done
if command -v b3sum >/dev/null; then
    checksum=b3sum
elif command -v cksum >/dev/null; then
    checksum=cksum
else
    fail 'Install b3sum or POSIX cksum to compare files.'
fi
IFS= read -r root || exit 1
case "$root" in /*) ;; *) root="./$root" ;; esac
mkdir -p "$root" && cd -P "$root" || fail "Cannot open remote folder: $root"
exec 9<.
flock -n 9 || fail 'Cannot lock remote folder. Is another deploy running?'
pwd -P
printf '%s\n' "$checksum"
while IFS= read -r verb; do
    set --
    while IFS= read -r name && [ -n "$name" ]; do
        p="./$name"
        [ ! -L "$p" ] || fail "Remote symbolic link: $name"
        if [ "$verb" = dirs ]; then
            [ -d "$p" ] || mkdir "$p" || fail "Cannot create folder: $name"
        elif [ "$verb" = stat ] && [ ! -e "$p" ]; then
            printf 'missing %s\n' "$p"
        else
            [ -f "$p" ] || fail "Not a regular file: $name"
            set -- "$@" "$p"
        fi
    done
    if [ "$#" -gt 0 ]; then
        case "$verb" in
            stat) stat -c '%s %i %z %n' "$@" || fail 'Cannot inspect remote files' ;;
            hash) "$checksum" "$@" || fail "Cannot hash remote files using $checksum" ;;
        esac
    fi
    printf 'OK\n'
done
"#;

// Bound command argument sizes even for deep Linux paths.
const BATCH: usize = 128;
type Stream = BufStream<ChannelStream<client::Msg>>;
pub(super) type Snapshot = HashMap<String, String>;

pub(super) struct Remote {
    stream: Stream,
    algorithm: Algorithm,
    pub root: String,
}

impl Remote {
    pub async fn open(
        session: &client::Handle<HostVerifier>,
        destination: &str,
        items: &[Item],
    ) -> Result<Self, Error> {
        let channel = timeout(IO_TIMEOUT, session.channel_open_session()).await??;
        let command = format!("sh -c '{}'", COMMAND.replace('\'', "'\\''"));
        timeout(IO_TIMEOUT, channel.exec(true, command)).await??;
        let mut stream = BufStream::new(channel.into_stream());
        timeout(IO_TIMEOUT, async {
            stream.write_all(destination.as_bytes()).await?;
            stream.write_all(b"\n").await?;
            stream.flush().await
        })
        .await??;
        let root = response(&mut stream).await?;
        if !root.starts_with('/') {
            return Err(Error::Failed("Invalid remote working directory.".into()));
        }
        let algorithm = match response(&mut stream).await?.as_str() {
            "b3sum" => Algorithm::Blake3,
            "cksum" => Algorithm::Crc32,
            _ => return Err(Error::Failed("Unsupported remote checksum command.".into())),
        };
        let mut remote = Self {
            stream,
            root,
            algorithm,
        };
        // Lexicographic order puts each ancestor before its descendants. Never
        // traverse a link below the selected root, including on a first upload.
        let parents: BTreeSet<_> = items
            .iter()
            .flat_map(|item| item.name.match_indices('/').map(|(i, _)| &item.name[..i]))
            .collect();
        if !parents.is_empty() {
            remote.request("dirs", parents).await?;
            remote.finish().await?;
        }
        Ok(remote)
    }

    async fn request<'a>(
        &mut self,
        verb: &str,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), Error> {
        timeout(IO_TIMEOUT, async {
            self.stream.write_all(verb.as_bytes()).await?;
            for name in paths {
                self.stream.write_all(b"\n").await?;
                self.stream.write_all(name.as_bytes()).await?;
            }
            self.stream.write_all(b"\n\n").await?;
            self.stream.flush().await
        })
        .await??;
        Ok(())
    }

    async fn finish(&mut self) -> Result<(), Error> {
        if response(&mut self.stream).await? != "OK" {
            return Err(Error::Failed(
                "Unexpected response from the SSH server.".into(),
            ));
        }
        Ok(())
    }

    pub async fn snapshot(&mut self, items: &[&Item]) -> Result<Snapshot, Error> {
        let mut snapshot = Snapshot::with_capacity(items.len());
        for batch in items.chunks(BATCH) {
            self.request("stat", batch.iter().map(|item| item.name.as_str()))
                .await?;
            for _ in batch {
                let line = response(&mut self.stream).await?;
                let (stamp, name) = line
                    .split_once(" ./")
                    .ok_or_else(|| Error::Failed("Invalid remote stat response.".into()))?;
                snapshot.insert(name.to_owned(), stamp.to_owned());
            }
            self.finish().await?;
            if batch.iter().any(|item| !snapshot.contains_key(&item.name)) {
                return Err(Error::Failed("Incomplete remote inventory.".into()));
            }
        }
        Ok(snapshot)
    }

    pub async fn changed<'a>(
        &mut self,
        items: &'a [Item],
        snapshot: &Snapshot,
        progress: &Notify<'_>,
    ) -> Result<Vec<&'a Item>, Error> {
        let algorithm = self.algorithm;
        let mut changed = vec![true; items.len()];
        let mut candidates = Vec::new();
        let mut bytes = 0;
        for (index, item) in items.iter().enumerate() {
            let size = snapshot[&item.name]
                .split_once(' ')
                .and_then(|(size, _)| size.parse().ok());
            if size == Some(item.size) {
                candidates.push(index);
                // Count both local bytes read and bytes confirmed by a remote hash.
                bytes += 2 * item.size;
            }
        }
        let mut checked = items.len() - candidates.len();
        let mut hashed = 0;
        let report = |checked, hashed, waiting_for| {
            progress(Progress::Comparing {
                algorithm,
                checked,
                total: items.len(),
                hashed,
                bytes,
                waiting_for,
            })
        };
        report(checked, hashed, None);
        for batch in candidates.chunks(BATCH) {
            // Checksum tools can buffer stdout until exit. Pipeline smaller groups
            // for large Archives, without adding a network round trip per group.
            let mut groups = Vec::new();
            let mut start = 0;
            let mut size = 0;
            for (i, &index) in batch.iter().enumerate() {
                size += items[index].size;
                if size >= 32 * 1024 * 1024 || i + 1 == batch.len() {
                    let group = &batch[start..=i];
                    self.request("hash", group.iter().map(|&j| items[j].name.as_str()))
                        .await?;
                    groups.push(group);
                    start = i + 1;
                    size = 0;
                }
            }
            // Serialize progress from parallel readers so the bar never regresses.
            let read = Mutex::new(hashed);
            let advance = |n| {
                let mut done = read.lock().unwrap();
                *done += n;
                report(checked, *done, None);
            };
            let hashes = workers::run(|| {
                batch
                    .par_iter()
                    .map_init(
                        || vec![0; 256 * 1024],
                        |buffer, &index| items[index].digest(algorithm, buffer, &advance),
                    )
                    .collect::<Result<Vec<_>, _>>()
            })?;
            hashed = read.into_inner().unwrap();
            let mut local = hashes.into_iter();
            for group in groups {
                for &index in group {
                    let item = &items[index];
                    report(checked, hashed, Some(item.name.clone()));
                    let line = response(&mut self.stream).await?;
                    let digest = local.next().expect("one local digest per candidate");
                    changed[index] = !digest.matches(&line, item).ok_or_else(|| {
                        Error::Failed(format!("Invalid {algorithm} checksum for {}.", item.name))
                    })?;
                    checked += 1;
                    hashed += item.size;
                }
                self.finish().await?;
            }
            report(checked, hashed, None);
        }
        Ok(items
            .iter()
            .zip(changed)
            .filter_map(|(item, send)| send.then_some(item))
            .collect())
    }
}

async fn response(stream: &mut Stream) -> Result<String, Error> {
    let mut line = String::new();
    timeout(IO_TIMEOUT, stream.take(8192).read_line(&mut line)).await??;
    if !line.ends_with('\n') {
        return Err(Error::Failed(
            "SSH command disconnected. Check shell access and folder permissions.".into(),
        ));
    }
    line.pop();
    if let Some(message) = line.strip_prefix("ERROR ") {
        return Err(Error::Failed(format!("Linux server: {message}")));
    }
    Ok(line)
}
