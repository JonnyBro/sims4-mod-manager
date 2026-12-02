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
	/// Best match for the search text first; without text, the same as popularity.
	#[default]
	Relevance,
	Popularity,
	Updated,
	Name,
	Downloads,
}

impl Sort {
	/// The API's `sortField` numbers.
	fn field(self) -> u32 {
		match self {
			Self::Relevance | Self::Popularity => 2,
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
	#[serde(default)]
	pub screenshots: Vec<Screenshot>,
	#[serde(default)]
	pub categories: Vec<Category>,
	#[serde(default)]
	pub class_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
	#[serde(default)]
	pub title: String,
	#[serde(default)]
	pub thumbnail_url: String,
	#[serde(default)]
	pub url: String,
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
	#[serde(default)]
	pub id: u64,
	pub name: String,
	/// The author's profile on the website.
	#[serde(default)]
	pub url: String,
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
	#[serde(default)]
	pub dependencies: Vec<Dependency>,
	/// 1 is a release, 2 a beta, 3 an alpha.
	#[serde(default)]
	pub release_type: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
	pub mod_id: u64,
	/// 2 is optional, 3 required, 5 incompatible; others are not about installing.
	pub relation_type: u32,
}

impl Dependency {
	pub const OPTIONAL: u32 = 2;
	pub const REQUIRED: u32 = 3;
	pub const INCOMPATIBLE: u32 = 5;
}

/// A section of the website, like "Create a Sim", or a category inside one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
	pub id: u64,
	pub name: String,
	#[serde(default)]
	pub class_id: Option<u64>,
	#[serde(default)]
	pub is_class: Option<bool>,
}

impl Category {
	pub fn is_class(&self) -> bool {
		self.is_class == Some(true)
	}
}

/// What a search looks for besides its text.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Search {
	pub query: String,
	pub sort: Sort,
	pub category: Option<Category>,
	/// `(id, name)`; the name is only for showing.
	pub author: Option<(u64, String)>,
}

/// Everything the mod's page in the app shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ModPage {
	pub item: Mod,
	/// Newest first.
	pub files: Vec<File>,
	/// The description as plain text.
	pub description: String,
	/// Mods any of the files depend on.
	pub dependencies: Vec<Mod>,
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
	/// The same mod with `file` as its main file, so installing it takes that file.
	pub fn with_file(&self, file: &File) -> Mod {
		let mut item = self.clone();
		item.main_file_id = file.id;
		if !item.latest_files.iter().any(|f| f.id == file.id) {
			item.latest_files.push(file.clone());
		}
		item
	}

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
	/// How many mods match in all.
	pub total: u32,
	/// Every result is in `mods` already, ranked here, so pages are cut from it.
	pub complete: bool,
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

#[derive(Clone)]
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
	pub async fn search(&self, search: &Search, index: u32) -> Result<Page, net::Error> {
		let sort = search.sort;
		let mut url = format!(
			"{API}/mods/search?gameId={GAME_ID}&searchFilter={}&index={index}&pageSize={PAGE_SIZE}",
			encode(&search.query),
		);
		// With text and no sort the API keeps its own order of matches.
		if sort != Sort::Relevance || search.query.trim().is_empty() {
			url.push_str(&format!(
				"&sortField={}&sortOrder={}",
				sort.field(),
				if sort == Sort::Name { "asc" } else { "desc" }
			));
		}
		match &search.category {
			Some(c) if c.is_class() => url.push_str(&format!("&classId={}", c.id)),
			Some(c) => url.push_str(&format!("&categoryId={}", c.id)),
			None => {}
		}
		if let Some((author, _)) = &search.author {
			url.push_str(&format!("&authorId={author}"));
		}
		let response: SearchResponse = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(Page {
			mods: response.data,
			total: response.pagination.total_count,
			complete: false,
		})
	}

	/// The API matches the text almost as typed. This asks it for the whole text, each
	/// word and the start of long words, then ranks what came back here.
	pub async fn smart_search(&self, search: &Search) -> Result<Page, net::Error> {
		let mut tasks = tokio::task::JoinSet::new();
		for (n, query) in candidate_queries(&search.query).into_iter().enumerate() {
			// The API also searches descriptions, so common words bury the mod named by
			// them; the whole text is read deeper and from two sides.
			let reads: &[(Sort, u32)] = if n == 0 {
				&[
					(Sort::Relevance, 0),
					(Sort::Relevance, 1),
					(Sort::Popularity, 0),
					(Sort::Popularity, 1),
					(Sort::Downloads, 0),
					(Sort::Downloads, 1),
				]
			} else {
				&[(Sort::Relevance, 0), (Sort::Popularity, 0)]
			};
			for &(sort, page) in reads {
				let api = self.clone();
				let asked = Search {
					query: query.clone(),
					sort,
					..search.clone()
				};
				tasks.spawn(async move { api.search(&asked, page * PAGE_SIZE).await });
			}
		}
		let mut found: Vec<Mod> = Vec::new();
		let mut error = None;
		while let Some(done) = tasks.join_next().await {
			match done {
				Ok(Ok(page)) => {
					for item in page.mods {
						if !found.iter().any(|m| m.id == item.id) {
							found.push(item);
						}
					}
				}
				Ok(Err(e)) => error = Some(e),
				Err(e) => error = Some(net::Error::Network(e.to_string())),
			}
		}
		if found.is_empty()
			&& let Some(error) = error
		{
			return Err(error);
		}
		let mut mods = rank(&search.query, found);
		match search.sort {
			Sort::Relevance => {}
			Sort::Popularity | Sort::Downloads => {
				mods.sort_by(|a, b| b.download_count.total_cmp(&a.download_count));
			}
			Sort::Updated => mods.sort_by(|a, b| b.date_modified.cmp(&a.date_modified)),
			Sort::Name => mods.sort_by_cached_key(|m| m.name.to_lowercase()),
		}
		Ok(Page {
			total: mods.len() as u32,
			mods,
			complete: true,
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

	/// The mod's files, newest first.
	pub async fn files(&self, mod_id: u64) -> Result<Vec<File>, net::Error> {
		let url = format!("{API}/mods/{mod_id}/files?pageSize={PAGE_SIZE}");
		let response: Data<Vec<File>> = parse(&self.client.get(&url, &self.headers()).await?)?;
		let mut files = response.data;
		files.sort_by(|a, b| b.file_date.cmp(&a.file_date));
		Ok(files)
	}

	/// What changed in a file, as plain text; empty when the author wrote nothing.
	pub async fn changelog(&self, mod_id: u64, file_id: u64) -> Result<String, net::Error> {
		let url = format!("{API}/mods/{mod_id}/files/{file_id}/changelog");
		let response: Data<String> = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(html_to_text(&response.data))
	}

	/// Every mod of an author, most downloaded first; the API stops at 10 000 results.
	pub async fn author_mods(&self, author: u64) -> Result<Vec<Mod>, net::Error> {
		let search = Search {
			sort: Sort::Downloads,
			author: Some((author, String::new())),
			..Search::default()
		};
		let mut mods = Vec::new();
		loop {
			let page = self.search(&search, mods.len() as u32).await?;
			let done = page.mods.is_empty();
			mods.extend(page.mods);
			if done || mods.len() as u32 >= page.total || mods.len() as u32 + PAGE_SIZE > 10_000 {
				return Ok(mods);
			}
		}
	}

	/// The mod's description as plain text.
	pub async fn description(&self, mod_id: u64) -> Result<String, net::Error> {
		let url = format!("{API}/mods/{mod_id}/description");
		let response: Data<String> = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(html_to_text(&response.data))
	}

	pub async fn categories(&self) -> Result<Vec<Category>, net::Error> {
		let url = format!("{API}/categories?gameId={GAME_ID}");
		let response: Data<Vec<Category>> = parse(&self.client.get(&url, &self.headers()).await?)?;
		Ok(response.data)
	}

	pub async fn mod_page(&self, mod_id: u64) -> Result<ModPage, net::Error> {
		let item = self
			.mods(&[mod_id])
			.await?
			.into_iter()
			.next()
			.ok_or(net::Error::Status(404))?;
		let files = self.files(mod_id).await?;
		// A broken description should not hide the files.
		let description = self.description(mod_id).await.unwrap_or_default();
		let mut ids: Vec<u64> = files
			.iter()
			.chain(&item.latest_files)
			.flat_map(|f| &f.dependencies)
			.filter(|d| d.mod_id != mod_id)
			.map(|d| d.mod_id)
			.collect();
		ids.sort_unstable();
		ids.dedup();
		let dependencies = self.mods(&ids).await.unwrap_or_default();
		Ok(ModPage {
			item,
			files,
			description,
			dependencies,
		})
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

/// Words people add that say nothing about which mod they mean.
const FILLER: [&str; 14] = [
	"the", "a", "an", "and", "of", "for", "by", "with", "to", "in", "on", "cc", "sims", "ts4",
];

/// Lowercase words of letters and digits.
fn words(text: &str) -> Vec<String> {
	text.to_lowercase()
		.split(|c: char| !c.is_alphanumeric())
		.filter(|w| !w.is_empty())
		.map(str::to_owned)
		.collect()
}

/// The words that tell mods apart; all of them when every one is filler.
fn meaningful(text: &str) -> Vec<String> {
	let all = words(text);
	let kept: Vec<String> = all
		.iter()
		.filter(|w| w.chars().count() >= 2 && !FILLER.contains(&w.as_str()))
		.cloned()
		.collect();
	if kept.is_empty() { all } else { kept }
}

/// What to ask the API for: the text, its words, and the start of long words so a
/// typo near the end still finds the mod.
fn candidate_queries(query: &str) -> Vec<String> {
	let query = query.trim();
	let mut out = vec![query.to_owned()];
	// A two-letter word alone matches half the site.
	let kept: Vec<String> = meaningful(query)
		.into_iter()
		.filter(|w| w.chars().count() >= 3)
		.collect();
	if kept.len() > 1 {
		out.extend(kept.iter().cloned());
	}
	for word in &kept {
		let chars: Vec<char> = word.chars().collect();
		if chars.len() >= 6 {
			out.push(chars[..chars.len() * 2 / 3].iter().collect());
		}
	}
	let mut seen = Vec::new();
	out.retain(|q| {
		!q.is_empty() && !seen.contains(&q.to_lowercase()) && {
			seen.push(q.to_lowercase());
			true
		}
	});
	out.truncate(4);
	out
}

/// Edits between two words, a swap of neighbours counting as one.
fn distance(a: &str, b: &str) -> usize {
	let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
	let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
	for (i, row) in rows.iter_mut().enumerate() {
		row[0] = i;
	}
	for (j, cell) in rows[0].iter_mut().enumerate() {
		*cell = j;
	}
	for i in 1..=a.len() {
		for j in 1..=b.len() {
			let cost = usize::from(a[i - 1] != b[j - 1]);
			let mut best = (rows[i - 1][j] + 1)
				.min(rows[i][j - 1] + 1)
				.min(rows[i - 1][j - 1] + cost);
			if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
				best = best.min(rows[i - 2][j - 2] + 1);
			}
			rows[i][j] = best;
		}
	}
	rows[a.len()][b.len()]
}

/// The same word give or take a typo: one for short words, two for long ones.
fn close(a: &str, b: &str) -> bool {
	let len = a.chars().count().max(b.chars().count());
	len >= 4 && distance(a, b) <= if len <= 6 { 1 } else { 2 }
}

/// How well one query word fits a list of words: whole, its start, inside, or with a typo.
fn fit(word: &str, list: &[String]) -> f64 {
	list.iter()
		.map(|w| {
			if w == word {
				1.0
			} else if w.starts_with(word)
				|| (word.starts_with(w.as_str()) && w.chars().count() >= 3)
			{
				0.75
			} else if word.chars().count() >= 3 && w.contains(word) {
				0.6
			} else if close(word, w) {
				0.5
			} else {
				0.0
			}
		})
		.fold(0.0, f64::max)
}

fn score(query: &str, item: &Mod) -> f64 {
	let asked = meaningful(query);
	if asked.is_empty() {
		return 0.0;
	}
	let name = words(&item.name);
	let author = words(&item.author());
	let summary = words(&item.summary);
	let mut total = 0.0;
	let mut matched = 0;
	for word in &asked {
		let best = (3.0 * fit(word, &name))
			.max(2.0 * fit(word, &author))
			.max(1.0 * fit(word, &summary));
		if best > 0.0 {
			matched += 1;
		}
		total += best;
	}
	if total == 0.0 {
		return 0.0;
	}
	let phrase = query.trim().to_lowercase();
	if !phrase.is_empty() && item.name.to_lowercase().contains(&phrase) {
		total += 4.0;
	}
	if matched == asked.len() {
		total += 2.0;
	}
	// Among equal matches the mod more people use comes first.
	total + (item.download_count + 1.0).log10() * 0.15
}

/// The mods that fit the query, best first; those that fit nothing are dropped.
pub fn rank(query: &str, mods: Vec<Mod>) -> Vec<Mod> {
	let mut scored: Vec<(f64, Mod)> = mods
		.into_iter()
		.map(|m| (score(query, &m), m))
		.filter(|(s, _)| *s > 0.0)
		.collect();
	scored.sort_by(|a, b| b.0.total_cmp(&a.0));
	scored.into_iter().map(|(_, m)| m).collect()
}

/// Paragraphs and list items on lines of their own, tags gone.
pub fn html_to_text(html: &str) -> String {
	let mut out = String::with_capacity(html.len());
	let mut rest = html;
	while let Some(open) = rest.find('<') {
		out.push_str(&rest[..open]);
		let Some(close) = rest[open..].find('>') else {
			rest = "";
			break;
		};
		let tag = rest[open + 1..open + close]
			.trim_start_matches('/')
			.to_ascii_lowercase();
		let name = tag
			.split(|c: char| c.is_whitespace() || c == '/')
			.next()
			.unwrap_or("");
		match name {
			"br" | "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "ul" | "ol" => {
				out.push('\n')
			}
			"li" if !rest[open + 1..].starts_with('/') => out.push_str("\n- "),
			_ => {}
		}
		rest = &rest[open + close + 1..];
	}
	out.push_str(rest);
	let text = crate::links::decode_entities(&out);
	// No more than one empty line in a row.
	let mut lines: Vec<&str> = Vec::new();
	for line in text.lines().map(str::trim_end) {
		if line.trim().is_empty() && lines.last().is_none_or(|l| l.trim().is_empty()) {
			continue;
		}
		lines.push(line);
	}
	lines.join("\n").trim().to_owned()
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

	fn named(id: u64, name: &str, author: &str, downloads: f64) -> Mod {
		serde_json::from_value(serde_json::json!({
			"id": id, "name": name, "authors": [{"name": author}], "downloadCount": downloads
		}))
		.unwrap()
	}

	#[test]
	fn ranks_loose_queries() {
		let mods = vec![
			named(1, "Eyelashes ~ Part 1, 2 and 3", "miikocc", 5e6),
			named(2, "3D Lashes Remake", "someone", 1e5),
			named(3, "Better Exceptions", "TwistedMexi", 9e6),
			named(4, "MC Command Center", "Deaderpool", 2e7),
		];
		let ids = |q: &str| {
			rank(q, mods.clone())
				.iter()
				.map(|m| m.id)
				.collect::<Vec<_>>()
		};
		assert_eq!(ids("eyelashes 3")[0], 1);
		assert_eq!(ids("eyelahses")[0], 1);
		assert_eq!(ids("command centre")[0], 4);
		assert_eq!(ids("mexi")[0], 3);
		assert!(ids("zzzz").is_empty());
	}

	#[test]
	fn names_beat_descriptions() {
		let mut career = named(1, "Artist (Active) Career", "KiaraSims4Mods", 7e5);
		career.summary = "This is an active career for Sims who like to Paint.".into();
		let knocking = named(2, "Who Is Knocking?", "TURBODRIVER", 1e4);
		assert_eq!(rank("who is", vec![career, knocking])[0].id, 2);
		assert_eq!(candidate_queries("who is"), ["who is"]);
	}

	#[test]
	fn asks_for_words_and_starts() {
		assert_eq!(
			candidate_queries("the eyelashes cc"),
			["the eyelashes cc", "eyelas"]
		);
		assert_eq!(distance("eyelahses", "eyelashes"), 1);
		assert!(close("centre", "center"));
		assert!(!close("hair", "hat"));
	}

	#[test]
	fn turns_descriptions_into_text() {
		let html = "<p>Hi &amp; welcome</p><p><br></p><ul><li>One</li><li>Two</li></ul><p>Bye</p>";
		assert_eq!(html_to_text(html), "Hi & welcome\n\n- One\n- Two\n\nBye");
	}

	#[test]
	fn encodes_queries() {
		assert_eq!(encode("mc command"), "mc%20command");
		assert_eq!(encode("ü&x"), "%C3%BC%26x");
	}
}
