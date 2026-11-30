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
	fn encodes_queries() {
		assert_eq!(encode("mc command"), "mc%20command");
		assert_eq!(encode("ü&x"), "%C3%BC%26x");
	}
}
