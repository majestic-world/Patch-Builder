//! Compare the built Update tree over SSH and publish changed files over SFTP.

mod profile;
mod remote;
mod ssh;
mod upload;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crc::{CRC_32_CKSUM, Crc, Table};
use tokio::runtime::Builder;

use crate::error::{BuildError, io_at};
use crate::manifest;
pub use profile::Profile;
use remote::Remote;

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

/// Negotiated once per SSH session, independent of the Source hash selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Blake3,
    Crc32,
}

impl fmt::Display for Algorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Blake3 => "BLAKE3",
            Self::Crc32 => "CRC32",
        })
    }
}

enum Digest {
    Blake3(blake3::Hash),
    Crc32(u32),
}

impl Digest {
    fn matches(&self, line: &str, item: &Item) -> Option<bool> {
        let (fields, name) = line.split_once(" ./")?;
        if name != item.name {
            return None;
        }
        match self {
            Self::Blake3(local) => Some(*local == blake3::Hash::from_hex(fields.trim_end()).ok()?),
            Self::Crc32(local) => {
                // POSIX cksum prints decimal CRC, byte length and file name.
                let (crc, size) = fields.split_once(' ')?;
                if size.parse::<u64>().ok()? != item.size {
                    return None;
                }
                Some(*local == crc.parse::<u32>().ok()?)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum Progress {
    ReadingLocal,
    Connecting,
    ReadingRemote,
    Comparing {
        algorithm: Algorithm,
        checked: usize,
        total: usize,
        hashed: u64,
        bytes: u64,
        waiting_for: Option<String>,
    },
    Verifying,
    Uploading {
        sent: u64,
        total: u64,
    },
    Publishing,
}

type Notify<'a> = dyn Fn(Progress) + Sync + 'a;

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

    fn digest(
        &self,
        algorithm: Algorithm,
        buffer: &mut [u8],
        advance: &dyn Fn(u64),
    ) -> Result<Digest, BuildError> {
        match algorithm {
            Algorithm::Blake3 => {
                let mut hasher = blake3::Hasher::new();
                self.read_chunks(buffer, advance, |chunk| {
                    hasher.update(chunk);
                })?;
                Ok(Digest::Blake3(hasher.finalize()))
            }
            Algorithm::Crc32 => {
                static CRC: Crc<u32, Table<16>> = Crc::<u32, Table<16>>::new(&CRC_32_CKSUM);
                let mut hasher = CRC.digest();
                self.read_chunks(buffer, advance, |chunk| hasher.update(chunk))?;
                // cksum appends the length, least-significant byte first, without
                // leading zeroes. This is not the Manifest's CRC-32/ISO-HDLC.
                let length = self.size.to_le_bytes();
                hasher.update(&length[..length.len() - self.size.leading_zeros() as usize / 8]);
                Ok(Digest::Crc32(hasher.finalize()))
            }
        }
    }

    fn read_chunks(
        &self,
        buffer: &mut [u8],
        advance: &dyn Fn(u64),
        mut update: impl FnMut(&[u8]),
    ) -> Result<(), BuildError> {
        let mut file = File::open(&self.path).map_err(io_at(&self.path))?;
        loop {
            let length = file.read(buffer).map_err(io_at(&self.path))?;
            if length == 0 {
                break;
            }
            update(&buffer[..length]);
            advance(length as u64);
        }
        Ok(())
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
        if name.contains(['\\', ':', '\0', '\r', '\n'])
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

pub fn run(tree: &Path, profile: &Profile, progress: &Notify<'_>) -> Result<Report, Error> {
    profile
        .validate()
        .map_err(|message| Error::Failed(message.into()))?;
    progress(Progress::ReadingLocal);
    let items = inventory(tree)?;
    Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(publish(&items, profile, progress))
}

async fn publish(
    items: &[Item],
    profile: &Profile,
    progress: &Notify<'_>,
) -> Result<Report, Error> {
    progress(Progress::Connecting);
    let session = ssh::connect(profile).await?;
    progress(Progress::ReadingRemote);
    let mut remote = Remote::open(&session, &profile.destination, items).await?;
    let all: Vec<_> = items.iter().collect();
    let snapshot = remote.snapshot(&all).await?;
    let changed = remote.changed(items, &snapshot, progress).await?;
    progress(Progress::Verifying);
    let report = Report {
        sent: changed.len() as u64,
        reused: (items.len() - changed.len()) as u64,
        bytes: changed.iter().map(|item| item.size).sum(),
    };
    for item in items {
        item.check()?;
    }
    if !changed.is_empty() {
        progress(Progress::Uploading {
            sent: 0,
            total: report.bytes,
        });
        let sftp = upload::start(&session).await?;
        upload::publish(
            &sftp,
            &mut remote,
            &snapshot,
            &changed,
            report.bytes,
            &|sent, total| {
                progress(if sent == total {
                    Progress::Publishing
                } else {
                    Progress::Uploading { sent, total }
                });
            },
        )
        .await?;
        sftp.close().await?;
    }
    Ok(report)
}

#[cfg(test)]
#[path = "../tests/unit/deploy.rs"]
mod tests;
