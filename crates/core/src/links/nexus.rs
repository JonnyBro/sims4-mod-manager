//! Nexus Mods through its public API, with the person's own key.
//!
//! The API hands out download links to Premium members only. Everyone else presses "Mod
//! Manager Download" on the site, which opens an nxm:// link carrying a one-time key.

use reqwest::Url;
use rust_i18n::t;
use serde::Deserialize;

use super::sites::{self, Choice, Page};
use super::{Error, Result};
use crate::net::Client;

/// The Sims 4 on Nexus.
pub const GAME: &str = "thesims4";

const API: &str = "https://api.nexusmods.com/v1";

/// A mod's page, without the tab or file it was opened on.
pub fn page_url(mod_id: u64) -> String {
	format!("https://www.nexusmods.com/{GAME}/mods/{mod_id}")
}

fn files_url(mod_id: u64, file_id: u64) -> String {
	format!("{}?tab=files&file_id={file_id}", page_url(mod_id))
}

/// `(mod, file)` from a page link; the file only when the link names one.
pub(super) fn ids(url: &Url) -> Option<(u64, Option<u64>)> {
	let parts = super::segments(url);
	// "/thesims4/mods/5" and the newer "/games/thesims4/mods/5".
	let at = parts.iter().position(|p| p == "mods")?;
	if parts.get(at.checked_sub(1)?)? != GAME {
		return None;
	}
	let mod_id = parts.get(at + 1)?.parse().ok()?;
	let file_id = super::query(url, "file_id").and_then(|f| f.parse().ok());
	Some((mod_id, file_id))
}

/// What a "Mod Manager Download" button opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nxm {
	pub mod_id: u64,
	pub file_id: u64,
	key: String,
	expires: String,
}

/// "nxm://thesims4/mods/5/files/12?key=..&expires=..&user_id=..".
pub fn parse_nxm(text: &str) -> Option<Nxm> {
	let url = Url::parse(text.trim()).ok()?;
	if url.scheme() != "nxm" || !url.host_str()?.eq_ignore_ascii_case(GAME) {
		return None;
	}
	let parts = super::segments(&url);
	let [mods, mod_id, files, file_id] = parts.as_slice() else {
		return None;
	};
	if mods != "mods" || files != "files" {
		return None;
	}
	Some(Nxm {
		mod_id: mod_id.parse().ok()?,
		file_id: file_id.parse().ok()?,
		key: super::query(&url, "key")?,
		expires: super::query(&url, "expires")?,
	})
}

#[derive(Debug, Clone, Deserialize)]
struct ModInfo {
	#[serde(default)]
	name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Files {
	files: Vec<File>,
}

#[derive(Debug, Clone, Deserialize)]
struct File {
	file_id: u64,
	#[serde(default)]
	name: String,
	#[serde(default)]
	version: Option<String>,
	#[serde(default)]
	category_name: Option<String>,
	#[serde(default)]
	file_name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Link {
	#[serde(rename = "URI")]
	uri: String,
}

/// The person behind a key.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct User {
	pub name: String,
	pub is_premium: bool,
}

async fn get<T: serde::de::DeserializeOwned>(client: &Client, path: &str) -> Result<T> {
	let key = client.nexus_key();
	if key.is_empty() {
		return Err(Error::Host(
			"Nexus Mods".into(),
			t!("link.nexus_no_key").into_owned(),
		));
	}
	let headers = [
		("apikey", key),
		("Accept", "application/json"),
		("Application-Name", "sims4-mod-manager"),
		("Application-Version", env!("CARGO_PKG_VERSION")),
	];
	let bytes = match client.get(&format!("{API}{path}"), &headers).await {
		Ok(bytes) => bytes,
		Err(crate::net::Error::Status(401)) => {
			return Err(Error::Host(
				"Nexus Mods".into(),
				t!("link.nexus_bad_key").into_owned(),
			));
		}
		Err(crate::net::Error::Status(404)) => return Err(Error::Gone),
		Err(crate::net::Error::Status(429)) => {
			return Err(Error::Host(
				"Nexus Mods".into(),
				t!("link.nexus_limit").into_owned(),
			));
		}
		Err(e) => return Err(e.into()),
	};
	serde_json::from_slice(&bytes).map_err(|e| Error::Host("Nexus Mods".into(), e.to_string()))
}

/// Checks a key and tells whether its owner can download through the API.
pub async fn validate(client: &Client) -> Result<User> {
	get(client, "/users/validate.json").await
}

async fn mod_name(client: &Client, mod_id: u64) -> Result<String> {
	let info: ModInfo = get(client, &format!("/games/{GAME}/mods/{mod_id}.json")).await?;
	Ok(info.name)
}

async fn files(client: &Client, mod_id: u64) -> Result<Vec<File>> {
	let files: Files = get(client, &format!("/games/{GAME}/mods/{mod_id}/files.json")).await?;
	Ok(files.files)
}

/// The mod page's current files; old and archived ones are left out.
pub(super) async fn read(client: &Client, url: &Url) -> Result<Page> {
	let (mod_id, _) = ids(url).ok_or_else(|| Error::Unsupported(url.to_string()))?;
	let title = mod_name(client, mod_id).await?;
	let page = page(mod_id, title, &files(client, mod_id).await?);
	if page.choices.is_empty() {
		return Err(Error::NoFileLink(url.to_string()));
	}
	Ok(page)
}

fn page(mod_id: u64, title: String, files: &[File]) -> Page {
	let mut choices: Vec<Choice> = files
		.iter()
		.filter_map(|f| {
			let category = f.category_name.as_deref().unwrap_or("MAIN");
			let section = match category {
				"MAIN" => t!("link.nexus_main"),
				"UPDATE" => t!("link.nexus_update"),
				"OPTIONAL" => t!("link.nexus_optional"),
				"MISCELLANEOUS" => t!("link.nexus_misc"),
				_ => return None,
			};
			let label = if f.name.is_empty() {
				f.file_name.clone()
			} else {
				f.name.clone()
			};
			Some(Choice {
				key: sites::key_of(&label),
				label,
				link: files_url(mod_id, f.file_id),
				main: false,
				section: section.into_owned(),
				recommended: category == "MAIN",
				separate: category == "OPTIONAL",
				games: None,
				title: f.name.clone(),
				version: f.version.clone().unwrap_or_default(),
			})
		})
		.collect();
	sites::unique_keys(&mut choices);
	Page {
		title,
		version: String::new(),
		choices,
	}
}

/// The key of the file a link names, so it stays picked when its page lists several.
pub(super) async fn pick_of(client: &Client, mod_id: u64, file_id: u64) -> Result<Option<String>> {
	let page = read(
		client,
		&Url::parse(&page_url(mod_id)).map_err(|_| Error::Gone)?,
	)
	.await?;
	let link = files_url(mod_id, file_id);
	Ok(page
		.choices
		.iter()
		.find(|c| c.link == link)
		.map(|c| c.key.clone()))
}

/// The mod's name and the file's version, for an nxm link that names only ids.
pub(super) async fn describe(client: &Client, nxm: &Nxm) -> Result<(String, String, String)> {
	let title = mod_name(client, nxm.mod_id).await?;
	let all = files(client, nxm.mod_id).await?;
	let file = all.iter().find(|f| f.file_id == nxm.file_id);
	let version = file.and_then(|f| f.version.clone()).unwrap_or_default();
	let name = file.map(|f| f.file_name.clone()).unwrap_or_default();
	Ok((title, version, name))
}

/// Where the file can be downloaded from now. Without `nxm`, only Premium gets an answer.
pub(super) async fn download_url(
	client: &Client,
	mod_id: u64,
	file_id: u64,
	nxm: Option<&Nxm>,
) -> Result<String> {
	let mut path = format!("/games/{GAME}/mods/{mod_id}/files/{file_id}/download_link.json");
	if let Some(nxm) = nxm {
		path.push_str(&format!(
			"?key={}&expires={}",
			super::html::percent_encode(&nxm.key),
			super::html::percent_encode(&nxm.expires)
		));
	}
	let links: Vec<Link> = match get(client, &path).await {
		Ok(links) => links,
		Err(Error::Net(crate::net::Error::Status(403))) => {
			return Err(Error::Host(
				"Nexus Mods".into(),
				t!("link.nexus_premium", url = files_url(mod_id, file_id)).into_owned(),
			));
		}
		Err(e) => return Err(e),
	};
	links
		.into_iter()
		.next()
		.map(|l| l.uri)
		.ok_or_else(|| Error::NoFileLink(files_url(mod_id, file_id)))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_links() {
		let url = |t: &str| Url::parse(t).unwrap();
		assert_eq!(
			ids(&url("https://www.nexusmods.com/thesims4/mods/123")),
			Some((123, None))
		);
		assert_eq!(
			ids(&url(
				"https://www.nexusmods.com/games/thesims4/mods/123?tab=files&file_id=45"
			)),
			Some((123, Some(45)))
		);
		assert_eq!(ids(&url("https://www.nexusmods.com/skyrim/mods/123")), None);

		let nxm =
			parse_nxm("nxm://thesims4/mods/123/files/45?key=abc&expires=1700000000&user_id=9")
				.unwrap();
		assert_eq!((nxm.mod_id, nxm.file_id), (123, 45));
		assert_eq!(
			(nxm.key.as_str(), nxm.expires.as_str()),
			("abc", "1700000000")
		);
		assert_eq!(
			parse_nxm("nxm://skyrim/mods/1/files/2?key=a&expires=1"),
			None
		);
		assert_eq!(parse_nxm("nxm://thesims4/mods/1/files/2"), None);
	}

	#[test]
	fn lists_current_files() {
		let files: Files = serde_json::from_value(serde_json::json!({"files": [
			{"file_id": 1, "name": "Main File", "version": "1.2", "category_name": "MAIN", "file_name": "Mod-1-2.zip"},
			{"file_id": 2, "name": "Russian translation", "version": "1.0", "category_name": "OPTIONAL", "file_name": "ru.zip"},
			{"file_id": 3, "name": "Main File", "version": "1.1", "category_name": "OLD_VERSION", "file_name": "Mod-1-1.zip"}
		]}))
		.unwrap();
		let page = page(123, "Mod".into(), &files.files);
		assert_eq!(page.choices.len(), 2);
		assert!(page.choices[0].recommended);
		assert_eq!(page.choices[0].version, "1.2");
		assert!(page.choices[0].link.ends_with("file_id=1"));
		assert!(page.choices[1].separate);
	}
}
