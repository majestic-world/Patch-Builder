//! Publish the built Update tree, never the Source. One SSH channel carries the
//! inventory, server-side SHA-256 results and the changed files, in that order.

mod profile;
mod ssh;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;
use ring::digest::{Context, SHA256};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream};
use tokio::runtime::Builder;
use tokio::time::timeout;

use crate::error::{BuildError, io_at};
use crate::{manifest, workers};
pub use profile::Profile;

const RECEIVER: &str = include_str!("deploy/receiver.py");
const IO_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub enum Error {
    Trust(String),
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Trust(fingerprint) => write!(f, "Untrusted host: {fingerprint}"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<tokio::time::error::Elapsed> for Error {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Self::Failed("The Linux server stopped responding.".into())
    }
}

impl From<BuildError> for Error {
    fn from(error: BuildError) -> Self {
        Self::Failed(error.to_string())
    }
}

#[derive(Debug)]
pub struct Report {
    pub sent: u64,
    pub reused: u64,
    pub bytes: u64,
}

struct Item {
    name: String,
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}

impl Item {
    fn new(root: &Path, name: String) -> Result<Self, Error> {
        let path = root.join(&name);
        let info = path.symlink_metadata().map_err(io_at(&path))?;
        if !info.is_file() || !path.canonicalize()?.starts_with(root) {
            return Err(Error::Failed(format!(
                "Expected a regular file inside the Update tree: {name}"
            )));
        }
        Ok(Self {
            name,
            path,
            size: info.len(),
            modified: info.modified()?,
        })
    }

    fn check(&self) -> Result<(), Error> {
        let current = self.path.symlink_metadata().map_err(io_at(&self.path))?;
        if !current.is_file() || current.len() != self.size || current.modified()? != self.modified
        {
            return Err(Error::Failed(format!(
                "{} changed during deploy. Retry after Build.",
                self.name
            )));
        }
        Ok(())
    }

    fn digest(&self, buffer: &mut [u8]) -> Result<String, BuildError> {
        let mut file = File::open(&self.path).map_err(io_at(&self.path))?;
        let mut digest = Context::new(&SHA256);
        loop {
            let length = file.read(buffer).map_err(io_at(&self.path))?;
            if length == 0 {
                break;
            }
            digest.update(&buffer[..length]);
        }
        Ok(hex::encode(digest.finish()))
    }
}

fn inventory(tree: &Path) -> Result<Vec<Item>, Error> {
    let root = tree.canonicalize().map_err(io_at(tree))?;
    let index = Item::new(&root, manifest::FILE_NAME.into())?;
    let bytes = fs::read(&index.path).map_err(io_at(&index.path))?;
    let manifest = manifest::decode(&bytes).map_err(|error| BuildError::Manifest {
        path: index.path.clone(),
        error,
    })?;
    let mut items = Vec::with_capacity(manifest.files.len() + 1);
    for entry in manifest.files {
        let mut name = entry.path;
        if name.contains(['\\', ':', '\0'])
            || name.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(Error::Failed(format!(
                "Invalid path in manifest.json: {name}"
            )));
        }
        name.push_str(manifest::ARCHIVE_SUFFIX);
        items.push(Item::new(&root, name)?);
    }
    items.push(index);
    Ok(items)
}

pub fn run(
    tree: &Path,
    profile: &Profile,
    progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<Report, Error> {
    profile
        .validate()
        .map_err(|message| Error::Failed(message.into()))?;
    let items = inventory(tree)?;
    Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(publish(&items, profile, progress))
}

async fn response(stream: &mut (impl AsyncBufRead + Unpin), limit: usize) -> Result<String, Error> {
    let mut line = String::new();
    let mut reader = stream.take(limit.max(4096) as u64 + 1);
    timeout(IO_TIMEOUT, reader.read_line(&mut line)).await??;
    if !line.ends_with('\n') {
        return Err(Error::Failed("SSH receiver disconnected. Check that Python 3 is installed and SSH commands are allowed.".into()));
    }
    line.pop();
    if let Some(error) = line.strip_prefix("ERROR ") {
        return Err(Error::Failed(format!("Linux server: {error}")));
    }
    Ok(line)
}

async fn publish(
    items: &[Item],
    profile: &Profile,
    progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<Report, Error> {
    let session = ssh::connect(profile).await?;
    let channel = timeout(IO_TIMEOUT, session.channel_open_session()).await??;
    // Only the embedded program is shell-quoted. Paths and file names travel as JSON.
    let command = format!("python3 -I -c '{}'", RECEIVER.replace('\'', "'\\''"));
    timeout(IO_TIMEOUT, channel.exec(true, command)).await??;
    let mut stream = BufStream::new(channel.into_stream());
    let inventory: Vec<_> = items.iter().map(|item| (&item.name, item.size)).collect();
    let mut request =
        serde_json::to_vec(&(&profile.destination, inventory)).map_err(io::Error::other)?;
    request.push(b'\n');
    timeout(IO_TIMEOUT, stream.write_all(&request)).await??;
    timeout(IO_TIMEOUT, stream.flush()).await??;
    let sizes = response(&mut stream, items.len()).await?;
    if sizes.len() != items.len() || !sizes.bytes().all(|byte| matches!(byte, b'0' | b'1')) {
        return Err(Error::Failed(
            "Invalid file inventory from the Linux server.".into(),
        ));
    }

    // Hash only equal-size candidates, concurrently on both machines. Missing or
    // differently sized files go directly to upload, including on first deploy.
    let local = workers::run(|| {
        items
            .par_iter()
            .zip(sizes.as_bytes())
            .with_min_len(32)
            .map_init(Vec::new, |buffer, (item, &same_size)| {
                if same_size == b'0' {
                    return Ok(None);
                }
                buffer.resize(256 * 1024, 0);
                item.digest(buffer).map(Some)
            })
            .collect::<Result<Vec<_>, _>>()
    })?;
    let mut plan = Vec::with_capacity(items.len() + 1);
    let mut report = Report {
        sent: 0,
        reused: 0,
        bytes: 0,
    };
    for (item, hash) in items.iter().zip(local) {
        if let Some(hash) = hash
            && response(&mut stream, 64).await? == hash
        {
            plan.push(b'0');
            report.reused += 1;
        } else {
            plan.push(b'1');
            report.sent += 1;
            report.bytes += item.size;
        }
    }
    plan.push(b'\n');
    timeout(IO_TIMEOUT, stream.write_all(&plan)).await??;
    let mut buffer = vec![0; report.bytes.min(256 * 1024) as usize];
    let mut sent = 0;
    for (item, changed) in items.iter().zip(plan) {
        item.check()?;
        if changed == b'0' {
            continue;
        }
        let mut file = File::open(&item.path).map_err(io_at(&item.path))?;
        let mut remaining = item.size;
        while remaining > 0 {
            let length = remaining.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..length])
                .map_err(io_at(&item.path))?;
            if remaining == length as u64 {
                item.check()?;
            }
            timeout(IO_TIMEOUT, stream.write_all(&buffer[..length])).await??;
            remaining -= length as u64;
            sent += length as u64;
            progress(sent, report.bytes);
        }
    }
    timeout(IO_TIMEOUT, stream.flush()).await??;
    if response(&mut stream, 2).await? != "OK" {
        return Err(Error::Failed(
            "The Linux server did not confirm publication.".into(),
        ));
    }
    Ok(report)
}

#[cfg(test)]
#[path = "../tests/unit/deploy.rs"]
mod tests;
