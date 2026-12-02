//! GitHub repositories: the latest release and its files, from the public API.

use reqwest::Url;
use rust_i18n::t;
use serde_json::Value;

use super::sites::{self, Choice, Page};
use super::{Error, Result};
use crate::net::Client;

/// Release files the game or the installer can use; the source archives GitHub adds are
/// not among the assets.
const MOD_FILES: [&str; 5] = ["zip", "7z", "rar", "package", "ts4script"];

/// GitHub pages that are not repositories.
const NOT_OWNERS: [&str; 10] = [
	"orgs",
	"settings",
	"topics",
	"sponsors",
	"marketplace",
	"explore",
	"notifications",
	"login",
	"features",
	"collections",
];

/// `(owner, repo)` of a repository page; `None` for a file link or anything else.
pub(super) fn repo(url: &Url) -> Option<(String, String)> {
	let parts = super::segments(url);
	let (owner, name) = (parts.first()?, parts.get(1)?);
	if NOT_OWNERS.contains(&owner.as_str()) {
		return None;
	}
	// Release files, raw files and files in the tree are downloads, not pages.
	if matches!(
		parts.get(2..4),
		Some([a, b]) if a == "releases" && b == "download"
	) || matches!(parts.get(2).map(String::as_str), Some("raw" | "blob"))
	{
		return None;
	}
	let name = name.strip_suffix(".git").unwrap_or(name);
	Some((owner.clone(), name.to_owned()))
}

/// A file in the tree as its raw download.
pub(super) fn raw_link(url: &Url) -> Url {
	let parts = super::segments(url);
	if parts.get(2).map(String::as_str) != Some("blob") {
		return url.clone();
	}
	let mut raw = url.clone();
	let path: Vec<&str> = parts
		.iter()
		.enumerate()
		.map(|(i, p)| if i == 2 { "raw" } else { p.as_str() })
		.collect();
	raw.set_path(&path.join("/"));
	raw
}

pub(super) async fn read(client: &Client, url: &Url) -> Result<Page> {
	let (owner, name) = repo(url).ok_or_else(|| Error::Unsupported(url.to_string()))?;
	// Drafts and pre-releases are not "latest".
	let api = format!("https://api.github.com/repos/{owner}/{name}/releases/latest");
	let headers = [
		("User-Agent", "sims4-mod-manager"),
		("Accept", "application/vnd.github+json"),
	];
	let bytes = match client.get(&api, &headers).await {
		Ok(bytes) => bytes,
		// The repository is gone, or it has no releases.
		Err(crate::net::Error::Status(404)) => return Err(Error::NoFileLink(url.to_string())),
		Err(crate::net::Error::Status(403 | 429)) => {
			return Err(Error::Host(
				"GitHub".into(),
				t!("link.github_limit").into_owned(),
			));
		}
		Err(e) => return Err(e.into()),
	};
	let value: Value =
		serde_json::from_slice(&bytes).map_err(|e| Error::Host("GitHub".into(), e.to_string()))?;
	let page = release(&name, &value);
	if page.choices.is_empty() {
		return Err(Error::NoFileLink(url.to_string()));
	}
	Ok(page)
}

fn release(name: &str, value: &Value) -> Page {
	let tag = value["tag_name"].as_str().unwrap_or_default();
	let mut choices: Vec<Choice> = value["assets"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|a| {
			let file = a["name"].as_str()?;
			let link = a["browser_download_url"].as_str()?;
			let wanted = std::path::Path::new(file)
				.extension()
				.is_some_and(|e| MOD_FILES.iter().any(|m| e.eq_ignore_ascii_case(m)));
			wanted.then(|| Choice {
				key: sites::key_of(file),
				label: file.to_owned(),
				link: link.to_owned(),
				main: false,
				section: t!("link.github_files").into_owned(),
				recommended: false,
				separate: false,
				games: None,
				version: tag.to_owned(),
				title: std::path::Path::new(file)
					.file_stem()
					.map(|s| s.to_string_lossy().into_owned())
					.unwrap_or_default(),
			})
		})
		.collect();
	if choices.len() <= 3 {
		for choice in &mut choices {
			choice.recommended = true;
		}
	}
	sites::unique_keys(&mut choices);
	Page {
		title: name.to_owned(),
		version: tag.to_owned(),
		choices,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn url(text: &str) -> Url {
		Url::parse(text).unwrap()
	}

	#[test]
	fn finds_repositories() {
		let s4cl = Some(("DeviantGameMods".into(), "Sims4CommunityLibrary".into()));
		for text in [
			"https://github.com/DeviantGameMods/Sims4CommunityLibrary",
			"https://github.com/DeviantGameMods/Sims4CommunityLibrary/releases",
			"https://github.com/DeviantGameMods/Sims4CommunityLibrary/releases/tag/v3.23",
			"https://github.com/DeviantGameMods/Sims4CommunityLibrary.git",
		] {
			assert_eq!(repo(&url(text)), s4cl, "{text}");
		}
		for text in [
			"https://github.com/DeviantGameMods/Sims4CommunityLibrary/releases/download/v3.23/s.zip",
			"https://github.com/a/b/raw/main/x.package",
			"https://github.com/a/b/blob/main/x.package",
			"https://github.com/orgs/a",
			"https://github.com/someone",
		] {
			assert_eq!(repo(&url(text)), None, "{text}");
		}
		assert_eq!(
			raw_link(&url("https://github.com/a/b/blob/main/Mods/x.package")).as_str(),
			"https://github.com/a/b/raw/main/Mods/x.package"
		);
	}

	#[test]
	fn reads_releases() {
		let value = json!({
			"tag_name": "v3.23",
			"assets": [
				{"name": "sims4communitylib.v3.23.zip", "browser_download_url": "https://github.com/o/r/releases/download/v3.23/sims4communitylib.v3.23.zip"},
				{"name": "notes.txt", "browser_download_url": "https://github.com/o/r/releases/download/v3.23/notes.txt"}
			]
		});
		let page = release("Sims4CommunityLibrary", &value);
		assert_eq!(page.title, "Sims4CommunityLibrary");
		assert_eq!(page.version, "v3.23");
		assert_eq!(page.choices.len(), 1);
		assert!(page.choices[0].recommended);
		assert!(!page.choices[0].key.contains('3'));
	}
}
