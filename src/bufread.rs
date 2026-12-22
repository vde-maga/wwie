//! Leitor com buffer próprio.
//!
//! O `BufReader` da std invalida o buffer a cada `seek`, o que tornaria a
//! travessia dos blocos MKV (um salto por frame) num desastre de I/O. Este
//! leitor permite saltar dentro do buffer sempre que possível.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const CAPACITY: usize = 1 << 20;

pub struct BufFile {
    f: File,
    buf: Box<[u8]>,
    /// Offset do ficheiro correspondente a `buf[0]`.
    start: u64,
    /// Bytes válidos em `buf`.
    len: usize,
    /// Posição de leitura em `buf`.
    pos: usize,
    file_len: u64,
}

impl BufFile {
    pub fn open(path: &Path) -> Result<Self> {
        let f =
            File::open(path).with_context(|| format!("não consigo abrir {}", path.display()))?;
        let file_len = f.metadata()?.len();
        Ok(Self {
            f,
            buf: vec![0u8; CAPACITY].into_boxed_slice(),
            start: 0,
            len: 0,
            pos: 0,
            file_len,
        })
    }

    pub fn file_len(&self) -> u64 {
        self.file_len
    }

    /// Posição absoluta no ficheiro.
    pub fn pos(&self) -> u64 {
        self.start + self.pos as u64
    }

    fn fill(&mut self) -> Result<()> {
        let remaining = self.len - self.pos;
        if remaining > 0 && self.pos > 0 {
            self.buf.copy_within(self.pos..self.len, 0);
        }
        self.start += self.pos as u64;
        self.len = remaining;
        self.pos = 0;
        if self.start + self.len as u64 >= self.file_len {
            return Ok(());
        }
        let n = self
            .f
            .read(&mut self.buf[remaining..])
            .context("erro de leitura")?;
        self.len += n;
        Ok(())
    }

    pub fn byte(&mut self) -> Result<Option<u8>> {
        if self.pos >= self.len {
            self.fill()?;
            if self.pos >= self.len {
                return Ok(None);
            }
        }
        let b = self.buf[self.pos];
        self.pos += 1;
        Ok(Some(b))
    }

    pub fn read_exact(&mut self, out: &mut [u8]) -> Result<()> {
        let mut off = 0;
        while off < out.len() {
            if self.pos >= self.len {
                self.fill()?;
                if self.pos >= self.len {
                    bail!("fim de ficheiro inesperado");
                }
            }
            let n = (self.len - self.pos).min(out.len() - off);
            out[off..off + n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
            self.pos += n;
            off += n;
        }
        Ok(())
    }

    pub fn seek(&mut self, target: u64) -> Result<()> {
        if target >= self.start && target <= self.start + self.len as u64 {
            self.pos = (target - self.start) as usize;
            return Ok(());
        }
        self.f
            .seek(SeekFrom::Start(target))
            .context("erro de seek")?;
        self.start = target;
        self.len = 0;
        self.pos = 0;
        Ok(())
    }
}
