use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::future::join_all;
use ring::rand::{SecureRandom, SystemRandom};
use russh::{ChannelMsg, client};
use russh_sftp::client::{SftpSession, error::Error as SftpError};
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use tokio::io::AsyncWriteExt;
use tokio::time::timeout;

use super::remote::{Remote, Snapshot};
use super::ssh::HostVerifier;
use super::{Error, IO_TIMEOUT, Item};
use crate::error::io_at;

impl From<SftpError> for Error {
    fn from(error: SftpError) -> Self {
        Self::Failed(format!("SFTP: {error}"))
    }
}

pub(super) async fn start(session: &client::Handle<HostVerifier>) -> Result<SftpSession, Error> {
    let mut channel = timeout(IO_TIMEOUT, session.channel_open_session()).await??;
    timeout(IO_TIMEOUT, channel.request_subsystem(true, "sftp")).await??;
    loop {
        match timeout(IO_TIMEOUT, channel.wait()).await? {
            Some(ChannelMsg::WindowAdjusted { .. }) => continue,
            Some(ChannelMsg::Success) => break,
            _ => return Err(Error::Failed("The SSH server did not start SFTP. Enable Subsystem sftp internal-sftp in sshd_config.".into())),
        }
    }
    let sftp = timeout(IO_TIMEOUT, SftpSession::new(channel.into_stream())).await??;
    sftp.set_timeout(IO_TIMEOUT.as_secs());
    Ok(sftp)
}

struct Staged {
    temporary: String,
    target: String,
}

async fn stage(
    sftp: &SftpSession,
    root: &str,
    item: &Item,
    advance: &(dyn Fn(u64) + Sync),
) -> Result<Staged, Error> {
    let mut source = File::open(&item.path).map_err(io_at(&item.path))?;
    let target = format!("{root}/{}", item.name);
    let (parent, _) = target.rsplit_once('/').expect("absolute remote path");
    let mut id = [0; 16];
    SystemRandom::new()
        .fill(&mut id)
        .map_err(|_| Error::Failed("Cannot generate an upload name.".into()))?;
    let temporary = format!("{parent}/.patch-{}.part", hex::encode(id));
    let mut file = sftp
        .open_with_flags_and_attributes(
            temporary.as_str(),
            OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::EXCLUDE,
            FileAttributes {
                permissions: Some(0o600),
                ..Default::default()
            },
        )
        .await?;
    let write = async {
        let mut remaining = item.size;
        let mut buffer = vec![0; remaining.min(256 * 1024) as usize];
        while remaining > 0 {
            let length = remaining.min(buffer.len() as u64) as usize;
            source
                .read_exact(&mut buffer[..length])
                .map_err(io_at(&item.path))?;
            timeout(IO_TIMEOUT, file.write_all(&buffer[..length])).await??;
            remaining -= length as u64;
            advance(length as u64);
        }
        item.check()?;
        file.set_metadata(FileAttributes {
            permissions: Some(0o644),
            ..Default::default()
        })
        .await?;
        // Wait for all pipelined write acknowledgements before making the file public.
        timeout(IO_TIMEOUT, file.close()).await??;
        Ok::<_, Error>(())
    }
    .await;
    if let Err(error) = write {
        let _ = sftp.remove_file(temporary.as_str()).await;
        return Err(error);
    }
    Ok(Staged { temporary, target })
}

pub(super) async fn publish(
    sftp: &SftpSession,
    remote: &mut Remote,
    snapshot: &Snapshot,
    changed: &[&Item],
    total: u64,
    progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<(), Error> {
    let sent = AtomicU64::new(0);
    let advance = |n| progress(sent.fetch_add(n, Ordering::Relaxed) + n, total);
    // Limit both memory and temporary disk usage. The Manifest always has its
    // own batch and cannot start while an Archive is still pending.
    let (archives, manifest) =
        changed.split_at(changed.partition_point(|item| item.name != crate::manifest::FILE_NAME));
    for batch in archives.chunks(8).chain(manifest.chunks(1)) {
        let pending = join_all(
            batch
                .iter()
                .map(|item| stage(sftp, &remote.root, item, &advance)),
        )
        .await;
        let mut staged = Vec::with_capacity(batch.len());
        let mut failures = Vec::new();
        for (item, result) in batch.iter().zip(pending) {
            match result {
                Ok(file) => staged.push(file),
                Err(error) => failures.push(format!("{}: {error}", item.name)),
            }
        }
        let install = async {
            if !failures.is_empty() {
                return Err(Error::Failed(failures.join("\n")));
            }
            let latest = remote.snapshot(batch).await?;
            for item in batch {
                if latest[&item.name] != snapshot[&item.name] {
                    return Err(Error::Failed(format!(
                        "Remote file changed during deploy: {}",
                        item.name
                    )));
                }
            }
            let results = join_all(
                staged
                    .iter()
                    .map(|file| sftp.posix_rename(file.temporary.as_str(), file.target.as_str())),
            )
            .await;
            for result in results {
                if !result? {
                    return Err(Error::Failed(
                        "Atomic replacement requires the posix-rename@openssh.com SFTP extension."
                            .into(),
                    ));
                }
            }
            Ok(())
        }
        .await;
        if let Err(error) = install {
            for file in staged {
                let _ = sftp.remove_file(file.temporary).await;
            }
            return Err(error);
        }
    }
    Ok(())
}
