//! Mega keeps files encrypted; the key travels in the link after "#" and never reaches the server.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use aes::Aes128;
use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use reqwest::Url;
use serde_json::{Value, json};

use super::{Error, Host, How, Remote, Resolved, Result, safe_name, short_hash};
use crate::net::Client;

const API: &str = "https://g.api.mega.co.nz/cs";

#[derive(Debug, Clone)]
pub(super) struct FileKey {
	key: [u8; 16],
	nonce: [u8; 8],
	locator: Locator,
}

#[derive(Debug, Clone)]
enum Locator {
	Public(String),
	InFolder { folder: String, node: String },
}

impl FileKey {
	/// File keys are 32 bytes: the AES key is both halves xored, the nonce sits in the second half.
	fn new(full: &[u8], locator: Locator) -> Option<Self> {
		let full: &[u8; 32] = full.try_into().ok()?;
		let mut key = [0; 16];
		for (ix, byte) in key.iter_mut().enumerate() {
			*byte = full[ix] ^ full[ix + 16];
		}
		let mut nonce = [0; 8];
		nonce.copy_from_slice(&full[16..24]);
		Some(Self {
			key,
			nonce,
			locator,
		})
	}

	pub(super) fn stream(&self) -> Ctr {
		Ctr {
			cipher: Aes128::new(&Array::from(self.key)),
			nonce: self.nonce,
			counter: 0,
			block: [0; 16],
			used: 16,
		}
	}
}

/// AES-CTR over the whole file, fed chunk by chunk.
pub(super) struct Ctr {
	cipher: Aes128,
	nonce: [u8; 8],
	counter: u64,
	block: [u8; 16],
	used: usize,
}

impl Ctr {
	pub(super) fn apply(&mut self, data: &mut [u8]) {
		for byte in data {
			if self.used == 16 {
				let mut block = [0; 16];
				block[..8].copy_from_slice(&self.nonce);
				block[8..].copy_from_slice(&self.counter.to_be_bytes());
				let mut block = Array::from(block);
				self.cipher.encrypt_block(&mut block);
				self.block = block.into();
				self.counter += 1;
				self.used = 0;
			}
			*byte ^= self.block[self.used];
			self.used += 1;
		}
	}
}

/// Mega's base64: URL-safe, padding left out.
fn b64(text: &str) -> Option<Vec<u8>> {
	let mut out = Vec::with_capacity(text.len() * 3 / 4);
	let mut buffer = 0u32;
	let mut bits = 0;
	for c in text.bytes() {
		let value = match c {
			b'A'..=b'Z' => c - b'A',
			b'a'..=b'z' => c - b'a' + 26,
			b'0'..=b'9' => c - b'0' + 52,
			b'-' | b'+' => 62,
			b'_' | b'/' => 63,
			b'=' => break,
			_ => return None,
		};
		buffer = (buffer << 6) | u32::from(value);
		bits += 6;
		if bits >= 8 {
			bits -= 8;
			out.push((buffer >> bits) as u8);
		}
	}
	Some(out)
}

fn ecb_decrypt(key: &[u8; 16], data: &mut [u8]) {
	let cipher = Aes128::new(&Array::from(*key));
	for chunk in data.as_chunks_mut::<16>().0 {
		let mut block = Array::from(*chunk);
		cipher.decrypt_block(&mut block);
		*chunk = block.into();
	}
}

/// Node attributes: AES-CBC with a zero IV over "MEGA{json}".
fn attributes(at: &str, key: &[u8; 16]) -> Option<Value> {
	let mut data = b64(at)?;
	if data.is_empty() || !data.len().is_multiple_of(16) {
		return None;
	}
	let cipher = Aes128::new(&Array::from(*key));
	let mut previous = [0u8; 16];
	for chunk in data.as_chunks_mut::<16>().0 {
		let encrypted = *chunk;
		let mut block = Array::from(encrypted);
		cipher.decrypt_block(&mut block);
		for (ix, byte) in chunk.iter_mut().enumerate() {
			*byte = block[ix] ^ previous[ix];
		}
		previous = encrypted;
	}
	let text = data.strip_prefix(b"MEGA")?;
	let end = text.iter().rposition(|&b| b != 0)? + 1;
	serde_json::from_slice(&text[..end]).ok()
}

/// What the link names: a file, a folder, or a file or subfolder inside one.
#[derive(Debug, PartialEq, Eq)]
enum Link {
	File {
		handle: String,
		key: String,
	},
	Folder {
		id: String,
		key: String,
		inner: Option<String>,
	},
}

fn parse_link(url: &Url) -> Option<Link> {
	let parts = super::segments(url);
	let fragment = url.fragment().unwrap_or_default();
	match parts.first().map(String::as_str) {
		Some("file") => Some(Link::File {
			handle: parts.get(1)?.clone(),
			key: fragment.to_owned(),
		}),
		Some("folder") => {
			let mut pieces = fragment.split('/');
			let key = pieces.next()?.to_owned();
			let inner = match (pieces.next(), pieces.next()) {
				(Some("file" | "folder"), Some(h)) => Some(h.to_owned()),
				_ => None,
			};
			Some(Link::Folder {
				id: parts.get(1)?.clone(),
				key,
				inner,
			})
		}
		// Old links: "#!handle!key" and "#F!id!key".
		_ => {
			let mut pieces = fragment.split('!');
			match (pieces.next(), pieces.next(), pieces.next()) {
				(Some(""), Some(handle), Some(key)) => Some(Link::File {
					handle: handle.to_owned(),
					key: key.to_owned(),
				}),
				(Some("F"), Some(id), Some(key)) => Some(Link::Folder {
					id: id.to_owned(),
					key: key.to_owned(),
					inner: None,
				}),
				_ => None,
			}
		}
	}
}

async fn call(client: &Client, folder: Option<&str>, request: Value) -> Result<Value> {
	let mut url = format!("{API}?id={}", rand_id());
	if let Some(folder) = folder {
		url.push_str("&n=");
		url.push_str(folder);
	}
	for attempt in 0..4 {
		let bytes = client.post_json(&url, &json!([request]), &[]).await?;
		let value: Value = serde_json::from_slice(&bytes)
			.map_err(|e| Error::Host("Mega".into(), e.to_string()))?;
		let answer = value.get(0).cloned().unwrap_or(value);
		match answer.as_i64() {
			// "Try again": the server is busy.
			Some(-3) if attempt < 3 => {
				tokio::time::sleep(Duration::from_millis(500 << attempt)).await;
			}
			Some(code) => return Err(api_error(code)),
			None => return Ok(answer),
		}
	}
	Err(api_error(-3))
}

fn api_error(code: i64) -> Error {
	match code {
		-9 | -11 | -16 => Error::Gone,
		-17 | -18 => Error::Host("Mega".into(), rust_i18n::t!("link.mega_quota").into_owned()),
		code => Error::Host("Mega".into(), format!("code {code}")),
	}
}

fn rand_id() -> u32 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(1, |d| d.subsec_nanos())
}

fn bad_key() -> Error {
	Error::Host("Mega".into(), rust_i18n::t!("link.mega_key").into_owned())
}

pub(super) async fn resolve(client: &Client, url: &Url) -> Result<Resolved> {
	match parse_link(url).ok_or_else(|| Error::Unsupported(url.to_string()))? {
		Link::File { handle, key } => {
			let full = b64(&key).ok_or_else(bad_key)?;
			let key = FileKey::new(&full, Locator::Public(handle.clone())).ok_or_else(bad_key)?;
			let info = call(client, None, json!({"a": "g", "p": handle})).await?;
			let attrs = info["at"]
				.as_str()
				.and_then(|at| attributes(at, &key.key))
				.ok_or_else(bad_key)?;
			let name = attrs["n"].as_str().unwrap_or(&handle).to_owned();
			Ok(Resolved {
				host: Host::Mega,
				title: super::stem(&name),
				version: short_hash(attrs["c"].as_str().unwrap_or_default()),
				files: vec![Remote {
					url: String::new(),
					path: PathBuf::from(safe_name(&name)),
					size: info["s"].as_u64(),
					how: How::Mega(key),
				}],
			})
		}
		Link::Folder { id, key, inner } => folder(client, &id, &key, inner).await,
	}
}

struct Node {
	parent: String,
	name: String,
	is_file: bool,
	size: Option<u64>,
	key: Option<FileKey>,
	fingerprint: String,
}

async fn folder(client: &Client, id: &str, key: &str, inner: Option<String>) -> Result<Resolved> {
	let folder_key: [u8; 16] = b64(key)
		.and_then(|k| k.try_into().ok())
		.ok_or_else(bad_key)?;
	let listing = call(client, Some(id), json!({"a": "f", "c": 1, "r": 1, "ca": 1})).await?;
	let mut nodes: HashMap<String, Node> = HashMap::new();
	for raw in listing["f"].as_array().into_iter().flatten() {
		let (Some(handle), Some(kind)) = (raw["h"].as_str(), raw["t"].as_i64()) else {
			continue;
		};
		if kind > 1 {
			continue;
		}
		// "owner:key", sometimes several joined by "/".
		let Some(mut node_key) = raw["k"]
			.as_str()
			.and_then(|k| k.split('/').next())
			.and_then(|k| k.split_once(':'))
			.and_then(|(_, k)| b64(k))
		else {
			continue;
		};
		ecb_decrypt(&folder_key, &mut node_key);
		let is_file = kind == 0;
		let (attr_key, file_key) = if is_file {
			let locator = Locator::InFolder {
				folder: id.to_owned(),
				node: handle.to_owned(),
			};
			let Some(file_key) = FileKey::new(&node_key, locator) else {
				continue;
			};
			(file_key.key, Some(file_key))
		} else {
			let Ok(attr_key) = node_key.as_slice().try_into() else {
				continue;
			};
			(attr_key, None)
		};
		let attrs = raw["a"]
			.as_str()
			.and_then(|a| attributes(a, &attr_key))
			.unwrap_or_default();
		nodes.insert(
			handle.to_owned(),
			Node {
				parent: raw["p"].as_str().unwrap_or_default().to_owned(),
				name: attrs["n"].as_str().unwrap_or(handle).to_owned(),
				is_file,
				size: raw["s"].as_u64(),
				key: file_key,
				fingerprint: attrs["c"].as_str().unwrap_or_default().to_owned(),
			},
		);
	}
	if nodes.is_empty() {
		return Err(bad_key());
	}

	let root = match &inner {
		Some(handle) => handle.clone(),
		None => nodes
			.iter()
			.find(|(_, n)| !n.is_file && !nodes.contains_key(&n.parent))
			.map(|(h, _)| h.clone())
			.ok_or(Error::Gone)?,
	};
	let root_node = nodes.get(&root).ok_or(Error::Gone)?;
	let title = root_node.name.clone();

	// Path of a node below `root`, or `None` when it lies elsewhere.
	let path_of = |handle: &str| -> Option<PathBuf> {
		let mut names: Vec<&str> = Vec::new();
		let mut current = handle;
		for _ in 0..64 {
			if current == root {
				let mut path = PathBuf::new();
				for name in names.iter().rev() {
					path.push(safe_name(name));
				}
				return Some(path);
			}
			let node = nodes.get(current)?;
			names.push(node.name.as_str());
			current = &node.parent;
		}
		None
	};

	let mut files = Vec::new();
	let mut prints = Vec::new();
	if root_node.is_file {
		if let Some(key) = root_node.key.clone() {
			prints.push(root_node.fingerprint.clone());
			files.push(Remote {
				url: String::new(),
				path: PathBuf::from(safe_name(&root_node.name)),
				size: root_node.size,
				how: How::Mega(key),
			});
		}
	} else {
		for (handle, node) in &nodes {
			let (true, Some(key)) = (node.is_file, &node.key) else {
				continue;
			};
			let Some(path) = path_of(handle) else {
				continue;
			};
			prints.push(format!("{handle}{}", node.fingerprint));
			files.push(Remote {
				url: String::new(),
				path,
				size: node.size,
				how: How::Mega(key.clone()),
			});
		}
	}
	files.sort_by(|a, b| a.path.cmp(&b.path));
	prints.sort_unstable();
	Ok(Resolved {
		host: Host::Mega,
		title: if root_node.is_file {
			super::stem(&title)
		} else {
			title
		},
		files,
		version: short_hash(&prints.concat()),
	})
}

/// A fresh download address; Mega hands them out per request.
pub(super) async fn download_url(client: &Client, key: &FileKey) -> Result<String> {
	let info = match &key.locator {
		Locator::Public(handle) => {
			call(
				client,
				None,
				json!({"a": "g", "g": 1, "ssl": 1, "p": handle}),
			)
			.await?
		}
		Locator::InFolder { folder, node } => {
			call(
				client,
				Some(folder),
				json!({"a": "g", "g": 1, "ssl": 1, "n": node}),
			)
			.await?
		}
	};
	info["g"]
		.as_str()
		.filter(|g| !g.is_empty())
		.map(str::to_owned)
		.ok_or_else(|| Error::Host("Mega".into(), rust_i18n::t!("link.mega_quota").into_owned()))
}

#[cfg(test)]
mod tests {
	use super::*;

	// Taken from a public link to a creator's own upload.
	const KEY: &str = "Bd33s2qaNLDteGBkdwaitYVqvei_RH1slCoL4Bq6AOQ";
	const AT: &str = "idAnqOTX2k0uXiKcvdaiaX-YBjMyn_fZPAmLK01f82kwBmml00PDGSaSD6fPIxxs0VXa11weM_US551Fdb7Rw_a7bzV9KxzAc-mWzKanTapwgEVO5Kx7FBhuTRyvxuLn";

	#[test]
	fn decrypts_names() {
		let key = FileKey::new(&b64(KEY).unwrap(), Locator::Public("h".into())).unwrap();
		let attrs = attributes(AT, &key.key).unwrap();
		assert_eq!(
			attrs["n"],
			"simdertalia_witchycrystalshop_wallpapers.package"
		);
	}

	#[test]
	fn ctr_runs_across_chunks() {
		let key = FileKey::new(&[7; 32], Locator::Public("h".into())).unwrap();
		let mut whole = vec![0u8; 50];
		key.stream().apply(&mut whole);
		let mut parts = vec![0u8; 50];
		let mut stream = key.stream();
		let (a, b) = parts.split_at_mut(13);
		stream.apply(a);
		stream.apply(b);
		assert_eq!(whole, parts);
		assert_ne!(whole, vec![0u8; 50]);
	}

	#[test]
	fn parses_links() {
		let file = Url::parse("https://mega.nz/file/QtgTRIgL#abc").unwrap();
		assert_eq!(
			parse_link(&file),
			Some(Link::File {
				handle: "QtgTRIgL".into(),
				key: "abc".into()
			})
		);
		let inner = Url::parse("https://mega.nz/folder/F1#k1/file/H1").unwrap();
		assert_eq!(
			parse_link(&inner),
			Some(Link::Folder {
				id: "F1".into(),
				key: "k1".into(),
				inner: Some("H1".into())
			})
		);
		let old = Url::parse("https://mega.nz/#F!F1!k1").unwrap();
		assert!(matches!(parse_link(&old), Some(Link::Folder { .. })));
	}
}
