//! One SSH exec channel keeps the directory lock and batches Linux utilities.
//! File names are data on stdin, never shell source. Each request is a verb
//! followed by newline-delimited paths and a blank line.

use std::collections::{BTreeSet, HashMap};

use rayon::prelude::*;
use russh::{ChannelStream, client};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream};
use tokio::time::timeout;

use super::{Error, IO_TIMEOUT, Item, ssh::HostVerifier};
use crate::workers;

const COMMAND: &str = r#"
export LC_ALL=C
unset CDPATH
fail() { printf 'ERROR %s\n' "$1"; exit 1; }
for tool in stat sha256sum flock; do
    command -v "$tool" >/dev/null || fail "Missing command: $tool"
done
IFS= read -r root || exit 1
case "$root" in /*) ;; *) root="./$root" ;; esac
mkdir -p "$root" && cd -P "$root" || fail "Cannot open remote folder: $root"
exec 9<.
flock -n 9 || fail 'Cannot lock remote folder. Is another deploy running?'
pwd -P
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
            hash) sha256sum "$@" || fail 'Cannot hash remote files' ;;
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
        let mut remote = Self { stream, root };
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
    ) -> Result<Vec<&'a Item>, Error> {
        let mut changed = vec![false; items.len()];
        let mut candidates = Vec::with_capacity(BATCH);
        for (batch, flags) in items.chunks(BATCH).zip(changed.chunks_mut(BATCH)) {
            candidates.clear();
            for (index, item) in batch.iter().enumerate() {
                let stamp = &snapshot[&item.name];
                if stamp == "missing"
                    || stamp
                        .split_once(' ')
                        .and_then(|(size, _)| size.parse().ok())
                        != Some(item.size)
                {
                    flags[index] = true;
                } else {
                    candidates.push(index);
                }
            }
            if candidates.is_empty() {
                continue;
            }
            self.request(
                "hash",
                candidates.iter().map(|&index| batch[index].name.as_str()),
            )
            .await?;
            // The remote process hashes this batch while the local pool reads it.
            let hashes = workers::run(|| {
                candidates
                    .par_iter()
                    .map_init(
                        || vec![0; 256 * 1024],
                        |buffer, &index| batch[index].digest(buffer),
                    )
                    .collect::<Result<Vec<_>, _>>()
            })?;
            for (&index, local) in candidates.iter().zip(hashes) {
                let item = &batch[index];
                let line = response(&mut self.stream).await?;
                let Some((hash, name)) = line.split_once("  ./") else {
                    return Err(Error::Failed("Invalid sha256sum response.".into()));
                };
                if name != item.name
                    || hash.len() != 64
                    || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(Error::Failed(format!(
                        "Invalid checksum for {}.",
                        item.name
                    )));
                }
                flags[index] = hash != local;
            }
            self.finish().await?;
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
