//! Leitor mínimo de EBML (usado pelo MKV).

use crate::bufread::BufFile;
use anyhow::{anyhow, bail, Result};
use std::path::Path;

/// Elemento EBML já com o cabeçalho lido.
#[derive(Debug, Clone, Copy)]
pub struct Elem {
    pub id: u64,
    /// `None` = tamanho desconhecido (streaming).
    pub size: Option<u64>,
    /// Offset do primeiro byte do payload.
    pub payload: u64,
    /// Offset do primeiro byte do elemento (o ID).
    pub start: u64,
}

pub struct Ebml {
    pub r: BufFile,
}

impl Ebml {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            r: BufFile::open(path)?,
        })
    }

    pub fn pos(&self) -> u64 {
        self.r.pos()
    }

    pub fn seek(&mut self, p: u64) -> Result<()> {
        self.r.seek(p)
    }

    pub fn file_len(&self) -> u64 {
        self.r.file_len()
    }

    /// Lê um ID EBML, mantendo os bits de marca.
    pub fn read_id(&mut self) -> Result<Option<u64>> {
        let Some(first) = self.r.byte()? else {
            return Ok(None);
        };
        if first == 0 {
            bail!("EBML: ID inválido");
        }
        let len = first.leading_zeros() as usize + 1;
        if len > 4 {
            bail!("EBML: ID com {len} bytes");
        }
        let mut v = first as u64;
        for _ in 1..len {
            v = (v << 8)
                | self
                    .r
                    .byte()?
                    .ok_or_else(|| anyhow!("EBML: fim de ficheiro"))? as u64;
        }
        Ok(Some(v))
    }

    /// Lê um tamanho VINT. `None` significa "desconhecido".
    pub fn read_size(&mut self) -> Result<Option<u64>> {
        let first = self
            .r
            .byte()?
            .ok_or_else(|| anyhow!("EBML: fim de ficheiro"))?;
        if first == 0 {
            bail!("EBML: tamanho inválido");
        }
        let len = first.leading_zeros() as usize + 1;
        if len > 8 {
            bail!("EBML: tamanho com {len} bytes");
        }
        let mask = if len >= 8 { 0u8 } else { 0xFFu8 >> len };
        let mut v = (first & mask) as u64;
        let mut all_ones = (first & mask) == mask;
        for _ in 1..len {
            let b = self
                .r
                .byte()?
                .ok_or_else(|| anyhow!("EBML: fim de ficheiro"))?;
            v = (v << 8) | b as u64;
            all_ones &= b == 0xFF;
        }
        // Só o valor 0x01FFFFFFFFFFFFFF (8 bytes) é "desconhecido".
        if len == 8 && all_ones {
            return Ok(None);
        }
        Ok(Some(v))
    }

    pub fn elem(&mut self) -> Result<Option<Elem>> {
        let start = self.r.pos();
        let Some(id) = self.read_id()? else {
            return Ok(None);
        };
        let size = self.read_size()?;
        Ok(Some(Elem {
            id,
            size,
            payload: self.r.pos(),
            start,
        }))
    }

    pub fn uint(&mut self, size: u64) -> Result<u64> {
        if size == 0 {
            return Ok(0);
        }
        if size > 8 {
            bail!("EBML: uint com {size} bytes");
        }
        let mut v = 0u64;
        for _ in 0..size {
            v = (v << 8)
                | self
                    .r
                    .byte()?
                    .ok_or_else(|| anyhow!("EBML: fim de ficheiro"))? as u64;
        }
        Ok(v)
    }

    pub fn float(&mut self, size: u64) -> Result<f64> {
        match size {
            4 => {
                let mut b = [0u8; 4];
                self.r.read_exact(&mut b)?;
                Ok(f32::from_bits(u32::from_be_bytes(b)) as f64)
            }
            8 => {
                let mut b = [0u8; 8];
                self.r.read_exact(&mut b)?;
                Ok(f64::from_bits(u64::from_be_bytes(b)))
            }
            0 => Ok(0.0),
            _ => bail!("EBML: float com {size} bytes"),
        }
    }

    pub fn string(&mut self, size: u64) -> Result<String> {
        if size > 1 << 20 {
            bail!("EBML: string demasiado longa");
        }
        let mut b = vec![0u8; size as usize];
        self.r.read_exact(&mut b)?;
        while b.last() == Some(&0) {
            b.pop();
        }
        Ok(String::from_utf8_lossy(&b).into_owned())
    }

    /// Salta para o fim do elemento.
    pub fn skip(&mut self, el: &Elem) -> Result<()> {
        let size = el
            .size
            .ok_or_else(|| anyhow!("EBML: elemento 0x{:X} sem tamanho", el.id))?;
        self.seek(el.payload + size)
    }

    /// Fim do payload, quando conhecido.
    pub fn payload_end(&self, el: &Elem) -> Result<u64> {
        let size = el
            .size
            .ok_or_else(|| anyhow!("EBML: elemento 0x{:X} sem tamanho", el.id))?;
        Ok(el.payload + size)
    }
}

/// Lê um VINT simples (sem bits de marca), como o número de track de um Block.
pub fn read_vint_value(r: &mut BufFile) -> Result<(u64, usize)> {
    let first = r.byte()?.ok_or_else(|| anyhow!("bloco truncado"))?;
    if first == 0 {
        bail!("bloco: vint inválido");
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 {
        bail!("bloco: vint inválido");
    }
    let mut v = (first & if len >= 8 { 0 } else { 0xFFu8 >> len }) as u64;
    for _ in 1..len {
        v = (v << 8) | r.byte()?.ok_or_else(|| anyhow!("bloco truncado"))? as u64;
    }
    Ok((v, len))
}
