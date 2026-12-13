//! A Build: applies the last Scan's Plan to the Update tree, re-zipping only New and Changed files.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rayon::prelude::*;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::comparison::{ComparedFile, FileStatus};
use crate::error::{BuildError, io_at};
use crate::manifest::{self, HashAlgorithm, Manifest};
use crate::scan::{self, Plan};
use crate::workers;

pub struct Report {
    /// The Manifest the Update tree holds after the Build.
    pub manifest: Manifest,
    pub manifest_written: bool,
    pub rezipped: u64,
    pub removed_archives: u64,
}

/// Brings the Update tree in line with `plan`.
///
/// Refuses to run when the Update tree's Manifest moved since the Scan, and stops when a file to
/// re-zip no longer matches its scanned hash: the Manifest must describe exactly what the Archives hold.
/// `on_progress(done, total)` reports bytes of re-zipped files as they are read; it is called from worker threads.
pub fn run(plan: &Plan, on_progress: &(dyn Fn(u64, u64) + Sync)) -> Result<Report, BuildError> {
    workers::run(|| publish(plan, on_progress))
}

fn publish(plan: &Plan, on_progress: &(dyn Fn(u64, u64) + Sync)) -> Result<Report, BuildError> {
    if scan::read_manifest(&plan.update_tree)? != plan.previous {
        return Err(BuildError::UpdateTreeChanged);
    }
    fs::create_dir_all(&plan.update_tree).map_err(io_at(&plan.update_tree))?;

    // Largest files first, so a big file never starts last and leaves the other cores idle.
    let verify_reused = plan.previous.as_ref().is_some_and(|previous| {
        previous.hash_algorithm == HashAlgorithm::Crc32 && plan.algorithm.blake3()
    });
    let mut pending: Vec<&ComparedFile> = if verify_reused {
        plan.files.par_iter().filter(|file| {
            file.status != FileStatus::Unchanged || !scan::archive_matches_blake3(
                &manifest::archive_path(&plan.update_tree, &file.path), &file.hash,
            )
        }).collect()
    } else {
        plan.files.iter().filter(|file| file.status != FileStatus::Unchanged).collect()
    };
    pending.sort_unstable_by_key(|file| std::cmp::Reverse(file.size));
    let total = pending.iter().map(|file| file.size).sum();
    let done = AtomicU64::new(0);
    let advance = |bytes: u64| on_progress(done.fetch_add(bytes, Ordering::Relaxed) + bytes, total);
    on_progress(0, total);
    pending.par_iter().try_for_each_init(
        || vec![0; 256 * 1024],
        |buffer, file| write_archive(plan, file, buffer, &advance),
    )?;

    let mut removed_archives = 0;
    for path in &plan.removed {
        if remove_archive(&plan.update_tree, path)? {
            removed_archives += 1;
        }
    }

    let manifest_written = plan.changes_manifest();
    let manifest = if manifest_written {
        let manifest =
            Manifest { version: plan.next_version(), hash_algorithm: plan.algorithm, files: plan.entries() };
        // Written last: Launchers only see the new Manifest once every Archive it lists exists.
        manifest::write(&plan.update_tree, &manifest).map_err(io_at(&manifest::path_in(&plan.update_tree)))?;
        manifest
    } else {
        plan.previous.clone().expect("an unchanged Manifest exists")
    };

    Ok(Report { manifest, manifest_written, rezipped: pending.len() as u64, removed_archives })
}

/// Hash and compress the same chunks, then replace the Archive only after verification.
fn write_archive(
    plan: &Plan,
    file: &ComparedFile,
    buffer: &mut [u8],
    on_read: &(dyn Fn(u64) + Sync),
) -> Result<(), BuildError> {
    let archive = manifest::archive_path(&plan.update_tree, &file.path);
    let folder = archive.parent().expect("Archives live inside the Update tree");
    fs::create_dir_all(folder).map_err(io_at(folder))?;
    let mut staging = archive.as_os_str().to_owned();
    staging.push(".tmp");
    let staging = PathBuf::from(staging);
    let name = file.path.rsplit('/').next().unwrap_or(&file.path);
    let source: PathBuf = plan.source.join(&file.path);

    let written = (|| -> io::Result<((String, Option<String>), u64)> {
        let mut input = File::open(&source)?;
        let mut zip = ZipWriter::new(BufWriter::with_capacity(128 * 1024, File::create(&staging)?));
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1))
            // Fast Deflate can encode a literal in nine bits. Reserve ZIP64 for the output too.
            .large_file(file.size >= u64::from(u32::MAX) / 9 * 8);
        zip.start_file(name, options)?;
        let mut hashers = scan::Hashers::new(plan.algorithm.blake3(), plan.algorithm.crc32());
        let mut bytes_read = 0;
        loop {
            let read = match input.read(buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            let chunk = &buffer[..read];
            hashers.update(chunk);
            zip.write_all(chunk)?;
            bytes_read += read as u64;
            on_read(read as u64);
        }
        zip.finish()?.flush()?;
        Ok((hashers.finish().selected(plan.algorithm), bytes_read))
    })();
    let outcome = match written {
        Ok(((hash, crc32), size)) if hash == file.hash && crc32 == file.crc32 && size == file.size => {
            fs::rename(&staging, &archive).map_err(|error| BuildError::Io { path: archive.clone(), error })
        }
        Ok(_) => Err(BuildError::SourceChanged(file.path.clone())),
        Err(error) => Err(BuildError::Io { path: archive.clone(), error }),
    };
    if outcome.is_err() {
        // The staging file is incomplete or stale; losing it is harmless and the error says why.
        let _ = fs::remove_file(&staging);
    }
    outcome
}

/// Deletes the Archive of a file that left the Source, plus any folders it leaves empty.
fn remove_archive(update_tree: &Path, path: &str) -> Result<bool, BuildError> {
    let archive = manifest::archive_path(update_tree, path);
    match fs::remove_file(&archive) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(BuildError::Io { path: archive, error }),
    }
    let mut folder = archive.parent();
    while let Some(current) = folder.filter(|current| *current != update_tree) {
        // Stops at the first folder that still holds something.
        if fs::remove_dir(current).is_err() {
            break;
        }
        folder = current.parent();
    }
    Ok(true)
}

#[cfg(test)]
#[path = "../tests/unit/build.rs"]
mod tests;
