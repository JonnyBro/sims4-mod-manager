//! The index of a .package file (DBPF 2.1), without reading the resources.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use rust_i18n::t;

const HEADER_SIZE: usize = 96;
/// Real packages stay far below this; a larger count means a damaged header.
const MAX_ENTRIES: u32 = 4_000_000;

/// Resource types the mod list tells apart.
pub mod types {
	pub const CAS_PART: u32 = 0x034A_EECB;
	pub const OBJECT_DEFINITION: u32 = 0xC0DB_5AE7;
	pub const OBJECT_CATALOG: u32 = 0x319E_4F1D;
	pub const ANIMATION_CLIP: u32 = 0x6B20_C4F3;
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("{}", t!("dbpf.io", error = .0))]
	Io(#[from] std::io::Error),
	#[error("{}", t!("dbpf.not_dbpf"))]
	NotDbpf,
	#[error("{}", t!("dbpf.version", major = .0, minor = .1))]
	Version(u32, u32),
	#[error("{}", t!("dbpf.corrupt"))]
	Corrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceKey {
	pub type_id: u32,
	pub group: u32,
	pub instance: u64,
}

/// One resource as the index lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
	pub key: ResourceKey,
	/// Bytes in the file, compressed or not.
	pub size: u32,
	pub uncompressed: u32,
}

pub fn read_index(path: &Path) -> Result<Vec<ResourceKey>, Error> {
	Ok(read_entries(path)?.into_iter().map(|e| e.key).collect())
}

pub fn read_entries(path: &Path) -> Result<Vec<Entry>, Error> {
	let mut file = std::fs::File::open(path)?;
	let mut header = [0u8; HEADER_SIZE];
	file.read_exact(&mut header).map_err(|e| match e.kind() {
		std::io::ErrorKind::UnexpectedEof => Error::NotDbpf,
		_ => Error::Io(e),
	})?;
	if &header[..4] != b"DBPF" {
		return Err(Error::NotDbpf);
	}
	let (major, minor) = (u32_at(&header, 4), u32_at(&header, 8));
	if (major, minor) != (2, 1) {
		return Err(Error::Version(major, minor));
	}
	let count = u32_at(&header, 36);
	let size = u32_at(&header, 44) as usize;
	let position = u32_at(&header, 64) as u64;
	if count == 0 {
		return Ok(Vec::new());
	}
	if count > MAX_ENTRIES || size > count as usize * 36 + 16 {
		return Err(Error::Corrupt);
	}
	let mut index = vec![0u8; size];
	file.seek(SeekFrom::Start(position))?;
	file.read_exact(&mut index).map_err(|e| match e.kind() {
		std::io::ErrorKind::UnexpectedEof => Error::Corrupt,
		_ => Error::Io(e),
	})?;
	parse_index(&index, count)
}

fn parse_index(data: &[u8], count: u32) -> Result<Vec<Entry>, Error> {
	let mut reader = Reader { data, at: 0 };
	let flags = reader.u32()?;
	// Set bits mean the field is stored once here instead of in every entry.
	let mut constant = [None; 3];
	for (bit, slot) in constant.iter_mut().enumerate() {
		if flags & (1 << bit) != 0 {
			*slot = Some(reader.u32()?);
		}
	}
	let mut keys = Vec::with_capacity(count as usize);
	for _ in 0..count {
		let mut field = |ix: usize| match constant[ix] {
			Some(value) => Ok(value),
			None => reader.u32(),
		};
		let type_id = field(0)?;
		let group = field(1)?;
		let instance_high = field(2)?;
		let instance_low = reader.u32()?;
		let _position = reader.u32()?;
		let size = reader.u32()?;
		let uncompressed = reader.u32()?;
		// The top bit of the size says a compression type and a flag follow.
		if size & 0x8000_0000 != 0 {
			reader.u32()?;
		}
		keys.push(Entry {
			key: ResourceKey {
				type_id,
				group,
				instance: (u64::from(instance_high) << 32) | u64::from(instance_low),
			},
			size: size & 0x7FFF_FFFF,
			uncompressed,
		});
	}
	Ok(keys)
}

fn u32_at(data: &[u8], at: usize) -> u32 {
	u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

struct Reader<'a> {
	data: &'a [u8],
	at: usize,
}

impl Reader<'_> {
	fn u32(&mut self) -> Result<u32, Error> {
		let bytes = self.data.get(self.at..self.at + 4).ok_or(Error::Corrupt)?;
		self.at += 4;
		Ok(u32_at(bytes, 0))
	}
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	/// A package with these resources and no data; the reader never looks at data.
	pub(crate) fn package(keys: &[ResourceKey]) -> Vec<u8> {
		let mut index = 0u32.to_le_bytes().to_vec();
		for key in keys {
			for value in [
				key.type_id,
				key.group,
				(key.instance >> 32) as u32,
				key.instance as u32,
				0,
				0x8000_0010,
				32,
				0x5A42,
			] {
				index.extend_from_slice(&value.to_le_bytes());
			}
		}
		let mut header = vec![0u8; HEADER_SIZE];
		header[..4].copy_from_slice(b"DBPF");
		header[4..8].copy_from_slice(&2u32.to_le_bytes());
		header[8..12].copy_from_slice(&1u32.to_le_bytes());
		header[36..40].copy_from_slice(&(keys.len() as u32).to_le_bytes());
		header[44..48].copy_from_slice(&(index.len() as u32).to_le_bytes());
		header[64..68].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
		header.extend_from_slice(&index);
		header
	}

	#[test]
	fn reads_keys() {
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("a.package");
		let keys = [
			ResourceKey {
				type_id: types::CAS_PART,
				group: 0x8000_0000,
				instance: 0x8fd5_c745_4775_ef69,
			},
			ResourceKey {
				type_id: types::OBJECT_DEFINITION,
				group: 0,
				instance: 7,
			},
		];
		std::fs::write(&path, package(&keys)).unwrap();
		assert_eq!(read_index(&path).unwrap(), keys);
	}

	#[test]
	fn constant_fields() {
		let mut index = Vec::new();
		for value in [0b011u32, types::CAS_PART, 5, 0, 1, 0, 10, 10] {
			index.extend_from_slice(&value.to_le_bytes());
		}
		let keys: Vec<ResourceKey> = parse_index(&index, 1)
			.unwrap()
			.into_iter()
			.map(|e| e.key)
			.collect();
		assert_eq!(
			keys,
			[ResourceKey {
				type_id: types::CAS_PART,
				group: 5,
				instance: 1,
			}]
		);
	}

	#[test]
	fn rejects_other_files() {
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("a.package");
		std::fs::write(&path, b"PK\x03\x04 not a package").unwrap();
		assert!(matches!(read_index(&path), Err(Error::NotDbpf)));
		let mut data = package(&[ResourceKey {
			type_id: 1,
			group: 2,
			instance: 3,
		}]);
		data.truncate(HEADER_SIZE + 8);
		std::fs::write(&path, data).unwrap();
		assert!(matches!(read_index(&path), Err(Error::Corrupt)));
	}
}
