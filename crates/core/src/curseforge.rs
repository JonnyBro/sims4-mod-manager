//! The CurseForge API: searching The Sims 4 mods, their files and download links.

use serde::Deserialize;

use crate::net::{self, Client};

const API: &str = "https://api.curseforge.com/v1";
/// The Sims 4 on CurseForge.
pub const GAME_ID: u32 = 78062;
/// The API allows at most this many results per page.
pub const PAGE_SIZE: u32 = 50;

/// A key built into this binary, if the build had one.
pub fn built_in_key() -> Option<&'static str> {
	option_env!("S4MM_CURSEFORGE_KEY").filter(|k| !k.is_empty())
}

/// The key from the settings, or the built-in one.
pub fn key(settings_key: &str) -> Option<String> {
	let settings_key = settings_key.trim();
	if !settings_key.is_empty() {
		return Some(settings_key.to_owned());
	}
	built_in_key().map(str::to_owned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
	#[default]
	Popularity,
	Updated,
	Name,
	Downloads,
}

impl Sort {
	/// The API's `sortField` numbers.
	fn field(self) -> u32 {
		match self {
			Self::Popularity => 2,
			Self::Updated => 3,
			Self::Name => 4,
			Self::Downloads => 6,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mod {
	pub id: u64,
	pub name: String,
	#[serde(default)]
	pub summary: String,
	#[serde(default)]
	pub links: Links,
	#[serde(default)]
	pub logo: Option<Logo>,
	#[serde(default)]
	pub authors: Vec<Author>,
	#[serde(default)]
	pub download_count: f64,
	#[serde(default)]
	pub date_modified: String,
	#[serde(default)]
	pub main_file_id: u64,
	#[serde(default)]
	pub latest_files: Vec<File>,
	/// `Some(false)` when the author wants downloads only on the website.
	#[serde(default)]
	pub allow_mod_distribution: Option<bool>,
}

impl Mod {
	pub fn author(&self) -> String {
		self.authors
			.iter()
			.map(|a| a.name.as_str())
			.collect::<Vec<_>>()
			.join(", ")
	}

	/// The file the author marks as main, or the newest one.
	pub fn main_file(&self) -> Option<&File> {
		self.latest_files
			.iter()
			.find(|f| f.id == self.main_file_id)
			.or_else(|| {
				self.latest_files
					.iter()
					.max_by(|a, b| a.file_date.cmp(&b.file_date))
			})
	}

	pub fn downloads_allowed(&self) -> bool {
		self.allow_mod_distribution != Some(false)
	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Links {
	#[serde(default)]
	pub website_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Logo {
	#[serde(default)]
	pub thumbnail_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Author {
	pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
	pub id: u64,
	#[serde(default)]
	pub display_name: String,
	pub file_name: String,
	#[serde(default)]
	pub file_date: String,
	#[serde(default)]
	pub file_length: u64,
	/// Missing when the author turned off downloads outside the website.
	#[serde(default)]
	pub download_url: Option<String>,
	#[serde(default)]
	pub hashes: Vec<Hash>,
	#[serde(default)]
	pub file_fingerprint: u64,
	/// The files inside an archive, each with its own fingerprint.
	#[serde(default)]
	pub modules: Vec<Module>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Module {
	#[serde(default)]
	pub name: String,
	#[serde(default)]
	pub fingerprint: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Hash {
	pub value: String,
	/// 1 is SHA-1, 2 is MD5.
	pub algo: u32,
}

impl File {
	pub fn sha1(&self) -> Option<String> {
		self.hashes
			.iter()
			.find(|h| h.algo == 1)
			.map(|h| h.value.to_ascii_lowercase())
	}
}

impl Mod {
	/// The page that starts the download of `file_id` in a browser.
	pub fn download_page(&self, file_id: u64) -> String {
		format!(
			"{}/download/{file_id}",
			self.links.website_url.trim_end_matches('/')
		)
	}
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
	pub mods: Vec<Mod>,
	/// How many mods match in all, for "load more".
	pub total: u32,
}

#[derive(Deserialize)]
struct Data<T> {
	data: T,
}

/// A CurseForge file that one or more of the given fingerprints belong to.
#[derive(Debug, Clone, PartialEq)]
pub struct FingerprintMatch {
	pub mod_id: u64,
	pub file: File,
	pub fingerprints: Vec<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MatchEntry {
	id: u64,
	file: File,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FingerprintResponse {
	#[serde(default)]
	exact_matches: Vec<MatchEntry>,
	#[serde(default)]
	partial_matches: Vec<MatchEntry>,
	/// File id to the given fingerprints found inside that file.
	#[serde(default)]
	partial_match_fingerprints: std::collections::HashMap<String, Vec<u64>>,
}

impl FingerprintResponse {
	/// Which of `asked` each matched file holds, whole or inside its archive.
	fn matches(self, asked: &[u32]) -> Vec<FingerprintMatch> {
		let in_list = |fp: u64| u32::try_from(fp).ok().filter(|fp| asked.contains(fp));
		let mut out = Vec::new();
		for entry in self.exact_matches {
			let mut fingerprints: Vec<u32> = std::iter::once(entry.file.file_fingerprint)
				.chain(entry.file.modules.iter().map(|m| m.fingerprint))
				.filter_map(in_list)
				.collect();
			fingerprints.dedup();
			if !fingerprints.is_empty() {
				out.push(FingerprintMatch {
					mod_id: entry.id,
					file: entry.file,
					fingerprints,
				});
			}
		}
		for entry in self.partial_matches {
			let mut fingerprints: Vec<u32> = self
				.partial_match_fingerprints
				.get(&entry.file.id.to_string())
				.into_iter()
				.flatten()
				.copied()
				.chain(entry.file.modules.iter().map(|m| m.fingerprint))
				.filter_map(in_list)
				.collect();
			fingerprints.sort_unstable();
			fingerprints.dedup();
			if !fingerprints.is_empty() {
				out.push(FingerprintMatch {
					mod_id: entry.id,
					file: entry.file,
					fingerprints,
				});
			}
		}
		out
	}
}

/// CurseForge's fingerprint: MurmurHash2 with seed 1 over the bytes that are not whitespace.
pub fn fingerprint(data: &[u8]) -> u32 {
	let kept = || {
		data.iter()
			.copied()
			.filter(|b| !matches!(b, 9 | 10 | 13 | 32))
	};
	murmur2(kept(), kept().count() as u32)
}

fn is_whitespace(b: &u8) -> bool {
	matches!(b, 9 | 10 | 13 | 32)
}

/// Calls `each` with every chunk of the file.
fn read_chunks(path: &std::path::Path, mut each: impl FnMut(&[u8])) -> std::io::Result<()> {
	use std::io::Read;

	let mut file = std::fs::File::open(path)?;
	let mut buf = vec![0u8; 1 << 16];
	loop {
		let n = file.read(&mut buf)?;
		if n == 0 {
			return Ok(());
		}
		each(&buf[..n]);
	}
}

/// The same, read in two passes so a big package never sits in memory whole.
pub fn fingerprint_file(path: &std::path::Path) -> std::io::Result<u32> {
	let mut length = 0u32;
	read_chunks(path, |chunk| {
		length = length.wrapping_add(chunk.iter().filter(|b| !is_whitespace(b)).count() as u32);
	})?;
	let mut bytes = Vec::new();
	let mut hasher = Murmur2::new(length);
	read_chunks(path, |chunk| {
		bytes.clear();
		bytes.extend(chunk.iter().copied().filter(|b| !is_whitespace(b)));
		hasher.feed(&bytes);
	})?;
	Ok(hasher.finish())
}

fn murmur2(data: impl Iterator<Item = u8>, length: u32) -> u32 {
	let mut hasher = Murmur2::new(length);
	let bytes: Vec<u8> = data.collect();
	hasher.feed(&bytes);
	hasher.finish()
}

const M: u32 = 0x5bd1_e995;

struct Murmur2 {
	h: u32,
	/// Bytes that do not fill a 4-byte word yet.
	tail: [u8; 4],
	filled: usize,
}

impl Murmur2 {
	fn new(length: u32) -> Self {
		Self {
			h: 1 ^ length,
			tail: [0; 4],
			filled: 0,
		}
	}

	fn feed(&mut self, bytes: &[u8]) {
		for &byte in bytes {
			self.tail[self.filled] = byte;
			self.filled += 1;
			if self.filled == 4 {
				let mut k = u32::from_le_bytes(self.tail);
				k = k.wrapping_mul(M);
				k ^= k >> 24;
				k = k.wrapping_mul(M);
				self.h = self.h.wrapping_mul(M) ^ k;
				self.filled = 0;
			}
		}
	}

	fn finish(mut self) -> u32 {
		let t = &self.tail;
		if self.filled >= 3 {
			self.h ^= u32::from(t[2]) << 16;
		}
		if self.filled >= 2 {
			self.h ^= u32::from(t[1]) << 8;
		}
		if self.filled >= 1 {
			self.h ^= u32::from(t[0]);
			self.h = self.h.wrapping_mul(M);
		}
		let mut h = self.h;
		h ^= h >> 13;
		h = h.wrapping_mul(M);
		h ^= h >> 15;
		h
	}
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchResponse {
	data: Vec<Mod>,
	pagination: Pagination,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
	total_count: u32,
}

fn parse<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, net::Error> {
	serde_json::from_slice(bytes).map_err(|e| net::Error::Network(e.to_string()))
}

pub struct Api {
	client: Client,
	key: String,
}

impl Api {
	pub fn new(key: String) -> Result<Self, net::Error> {
		Ok(Self {
			client: Client::new()?,
			key,
		})
	}

	fn headers(&self) -> [(&str, &str); 2] {
		[
			("x-api-key", self.key.as_str()),
			("Accept", "application/json"),
		]
	}

	/// `index` counts mods, not pages.
	pub async fn search(&self, query: &str, sort: Sort, index: u32) -> Result<Page, net::Error> {
		let url = format!(
			"{API}/mods/search?gameId={GAME_ID}&searchFilter={}&sortField={}&sortOrder={}&index={index}&pageSize={PAGE_SIZE}",
			encode(query),
			sort.field(),
			if sort == Sort::Name { "asc" } else { "desc" },
		);
		let response: SearchResponse = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(Page {
			mods: response.data,
			total: response.pagination.total_count,
		})
	}

	/// A mod by its link or id; the link's last part is the mod's slug.
	pub async fn find(&self, text: &str) -> Result<Option<Mod>, net::Error> {
		let text = text.trim().trim_end_matches('/');
		if let Ok(id) = text.parse::<u64>() {
			return Ok(self.mods(&[id]).await?.into_iter().next());
		}
		let slug = text.rsplit('/').next().unwrap_or(text);
		let url = format!(
			"{API}/mods/search?gameId={GAME_ID}&slug={}&pageSize=1",
			encode(slug)
		);
		let response: SearchResponse = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(response.data.into_iter().next())
	}

	/// Files on CurseForge that these fingerprints belong to, whole or inside an archive.
	pub async fn fingerprints(
		&self,
		fingerprints: &[u32],
	) -> Result<Vec<FingerprintMatch>, net::Error> {
		if fingerprints.is_empty() {
			return Ok(Vec::new());
		}
		let body = serde_json::json!({ "fingerprints": fingerprints });
		let url = format!("{API}/fingerprints/{GAME_ID}");
		let response: Data<FingerprintResponse> =
			parse(&self.client.post_json(&url, &body, &self.headers()).await?)?;
		Ok(response.data.matches(fingerprints))
	}

	pub async fn mods(&self, ids: &[u64]) -> Result<Vec<Mod>, net::Error> {
		if ids.is_empty() {
			return Ok(Vec::new());
		}
		let body = serde_json::json!({ "modIds": ids });
		let response: Data<Vec<Mod>> = parse(
			&self
				.client
				.post_json(&format!("{API}/mods"), &body, &self.headers())
				.await?,
		)?;
		Ok(response.data)
	}

	pub async fn file(&self, mod_id: u64, file_id: u64) -> Result<File, net::Error> {
		let url = format!("{API}/mods/{mod_id}/files/{file_id}");
		let response: Data<File> = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(response.data)
	}

	/// Fails with 403 when the author allows downloads only on the website.
	pub async fn download_url(&self, mod_id: u64, file_id: u64) -> Result<String, net::Error> {
		let url = format!("{API}/mods/{mod_id}/files/{file_id}/download-url");
		let response: Data<String> = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(response.data)
	}

	pub fn client(&self) -> &Client {
		&self.client
	}
}

/// Percent-encodes a query parameter.
fn encode(text: &str) -> String {
	let mut out = String::new();
	for byte in text.bytes() {
		if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
			out.push(byte as char);
		} else {
			out.push_str(&format!("%{byte:02X}"));
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_a_search_answer() {
		let json = r#"{"data":[{"id":12,"name":"Better Exceptions","summary":"Finds errors","links":{"websiteUrl":"https://www.curseforge.com/sims4/mods/better-exceptions"},"logo":{"thumbnailUrl":"https://x/t.png"},"authors":[{"name":"TwistedMexi"}],"downloadCount":1234.0,"dateModified":"2026-11-01T10:00:00Z","mainFileId":7,"latestFiles":[{"id":6,"displayName":"old","fileName":"a.zip","fileDate":"2026-01-01"},{"id":7,"displayName":"v4","fileName":"b.zip","fileDate":"2026-11-01","fileLength":100,"downloadUrl":null}],"allowModDistribution":true}],"pagination":{"index":0,"pageSize":50,"resultCount":1,"totalCount":321}}"#;
		let response: SearchResponse = parse(json.as_bytes()).unwrap();
		assert_eq!(response.pagination.total_count, 321);
		let m = &response.data[0];
		assert_eq!(m.author(), "TwistedMexi");
		assert_eq!(m.main_file().unwrap().display_name, "v4");
		assert!(m.downloads_allowed());
		assert_eq!(m.main_file().unwrap().download_url, None);
	}

	#[test]
	fn fingerprints_skip_whitespace() {
		assert_eq!(fingerprint(b""), 0x5bd1_5e36);
		assert_eq!(fingerprint(b" \t\r\n"), fingerprint(b""));
		assert_eq!(fingerprint(b"a b\nc"), fingerprint(b"abc"));
		let temp = tempfile::tempdir().unwrap();
		let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
		let path = temp.path().join("a.package");
		std::fs::write(&path, &data).unwrap();
		assert_eq!(fingerprint_file(&path).unwrap(), fingerprint(&data));
	}

	#[test]
	fn reads_partial_matches() {
		let json = r#"{"exactMatches":[],"partialMatches":[{"id":5,"file":{"id":77,"fileName":"m.zip","modules":[{"name":"a.package","fingerprint":111},{"name":"b.package","fingerprint":222}]}}],"partialMatchFingerprints":{"77":[111]}}"#;
		let response: FingerprintResponse = serde_json::from_str(json).unwrap();
		let found = response.matches(&[111, 333]);
		assert_eq!(found.len(), 1);
		assert_eq!(found[0].mod_id, 5);
		assert_eq!(found[0].fingerprints, [111]);
	}

	#[test]
	fn encodes_queries() {
		assert_eq!(encode("mc command"), "mc%20command");
		assert_eq!(encode("ü&x"), "%C3%BC%26x");
	}
}
