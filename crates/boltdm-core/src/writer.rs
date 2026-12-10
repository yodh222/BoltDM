use crate::types::CoreError;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// 256 KB per-worker write coalescing buffer.
/// Turns small TCP packets (8-16 KB) into large sequential aligned disk writes,
/// drastically reducing syscall overhead and NTFS fragmentation.
pub const WRITE_BUFFER_CAPACITY: usize = 256 * 1024;

/// Create parent directories and prepare/pre-allocate the `.boltdm` partial file.
/// For ranged downloads with known total size, pre-allocating upfront allows all
/// workers to write concurrently to exact byte offsets with zero final merge step.
pub fn prepare_part_file(part_path: &Path, total_size: Option<u64>) -> Result<(), CoreError> {
    if let Some(parent) = part_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent)?;
        }
    }

    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(part_path)?;

    #[cfg(windows)]
    try_mark_sparse(&file);

    if let Some(size) = total_size {
        if file.metadata()?.len() != size {
            file.set_len(size)?;
        }
    }

    Ok(())
}

/// Mark the `.boltdm` file as NTFS sparse on Windows before `set_len(total_size)`.
/// Without `FSCTL_SET_SPARSE`, writing the first chunk of a high-offset segment (e.g. 5.6 GB
/// into a 6.4 GB ISO) forces NTFS to synchronously zero-fill gigabytes on disk, stalling workers.
#[cfg(windows)]
fn try_mark_sparse(file: &File) {
    use std::os::windows::io::AsRawHandle;
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;

    #[link(name = "kernel32")]
    extern "system" {
        fn DeviceIoControl(
            h_device: *mut std::ffi::c_void,
            dw_io_control_code: u32,
            lp_in_buffer: *const std::ffi::c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut std::ffi::c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }

    let mut bytes_returned: u32 = 0;
    // Best-effort: succeeds on NTFS/ReFS, harmlessly ignored on FAT32/exFAT.
    unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
        );
    }
}

/// Open an independent write handle to the pre-allocated `.boltdm` file for a single worker.
pub struct BufferedPositionalWriter {
    file: File,
    buf: Vec<u8>,
    buf_offset: u64,
}

impl BufferedPositionalWriter {
    pub fn open(part_path: &Path) -> Result<Self, CoreError> {
        let file = OpenOptions::new().write(true).open(part_path)?;
        Ok(Self {
            file,
            buf: Vec::with_capacity(WRITE_BUFFER_CAPACITY),
            buf_offset: 0,
        })
    }

    /// Write `data` starting at exact byte `offset` in the file.
    pub fn write_at(&mut self, offset: u64, data: &[u8]) -> Result<(), CoreError> {
        if data.is_empty() {
            return Ok(());
        }

        // If buffer is currently non-empty and the new write isn't contiguous, flush first.
        if !self.buf.is_empty() && offset != self.buf_offset + self.buf.len() as u64 {
            self.flush()?;
        }

        if self.buf.is_empty() {
            self.buf_offset = offset;
        }

        // Fast path for chunks >= buffer capacity when buffer is empty.
        if self.buf.is_empty() && data.len() >= WRITE_BUFFER_CAPACITY {
            write_all_at(&self.file, offset, data)?;
            return Ok(());
        }

        if self.buf.len() + data.len() > WRITE_BUFFER_CAPACITY {
            self.flush()?;
            self.buf_offset = offset;
            if data.len() >= WRITE_BUFFER_CAPACITY {
                write_all_at(&self.file, offset, data)?;
                return Ok(());
            }
        }

        self.buf.extend_from_slice(data);
        Ok(())
    }

    /// Flush all buffered bytes to disk at `self.buf_offset`.
    pub fn flush(&mut self) -> Result<(), CoreError> {
        if self.buf.is_empty() {
            return Ok(());
        }
        write_all_at(&self.file, self.buf_offset, &self.buf)?;
        self.buf.clear();
        Ok(())
    }
}

impl Drop for BufferedPositionalWriter {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

/// Sequential buffered writer for non-range (single-stream) downloads.
pub struct SequentialWriter {
    writer: BufWriter<File>,
}

impl SequentialWriter {
    pub fn create(part_path: &Path) -> Result<Self, CoreError> {
        if let Some(parent) = part_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                fs::create_dir_all(parent)?;
            }
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part_path)?;
        Ok(Self {
            writer: BufWriter::with_capacity(WRITE_BUFFER_CAPACITY, file),
        })
    }

    pub fn write_all(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.writer.write_all(data)?;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), CoreError> {
        self.writer.flush()?;
        Ok(())
    }
}

/// Cross-platform positional write loop ensuring every byte is written.
#[cfg(windows)]
fn write_all_at(file: &File, mut offset: u64, mut buf: &[u8]) -> Result<(), CoreError> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let written = file.seek_write(buf, offset)?;
        if written == 0 {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write positional bytes",
            )));
        }
        buf = &buf[written..];
        offset += written as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn write_all_at(file: &File, mut offset: u64, mut buf: &[u8]) -> Result<(), CoreError> {
    use std::os::unix::fs::FileExt;
    while !buf.is_empty() {
        let written = file.write_at(buf, offset)?;
        if written == 0 {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write positional bytes",
            )));
        }
        buf = &buf[written..];
        offset += written as u64;
    }
    Ok(())
}

/// Compute a non-colliding destination path (`name (1).ext`, `name (2).ext`, etc.).
pub fn resolve_unique_path(save_dir: &Path, filename: &str) -> PathBuf {
    let candidate = save_dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let ext = path.extension().and_then(|e| e.to_str());

    for n in 1..=9999 {
        let alt = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        let p = save_dir.join(alt);
        if !p.exists() {
            return p;
        }
    }

    save_dir.join(format!("{stem}_{}", uuid::Uuid::new_v4()))
}

/// Atomically rename the finished `.boltdm` file to its final destination path.
pub fn finalize_part_file(part_path: &Path, desired_dest: &Path) -> Result<PathBuf, CoreError> {
    let final_dest = if desired_dest.exists() && desired_dest != part_path {
        let parent = desired_dest.parent().unwrap_or_else(|| Path::new("."));
        let name = desired_dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download.bin");
        resolve_unique_path(parent, name)
    } else {
        desired_dest.to_path_buf()
    };

    fs::rename(part_path, &final_dest)?;
    Ok(final_dest)
}
