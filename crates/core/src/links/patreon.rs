//! Patreon posts: the public API gives a post's attachments and text without a login.

use reqwest::Url;
use rust_i18n::t;
use serde_json::Value;

use super::sites::{self, Choice, Page};
use super::{BROWSER, Error, Result};
use crate::net::Client;

/// Attachments the game or the installer can use; screenshots and installers for Windows are left out.
const MOD_FILES: [&str; 5] = ["zip", "7z", "rar", "package", "ts4script"];

/// The number at the end of "/posts/first-kiss-mod-176476771".
pub(super) fn post_id(url: &Url) -> Option<String> {
	let parts = super::segments(url);
	let at = parts.iter().position(|p| p == "posts")?;
	let last = parts.get(at + 1)?;
	let id = last.rsplit('-').next()?;
	(!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())
}

pub(super) async fn read(client: &Client, url: &Url) -> Result<Page> {
	let id = post_id(url).ok_or_else(|| Error::Unsupported(url.to_string()))?;
	let api = format!(
		"https://www.patreon.com/api/posts/{id}?include=attachments_media\
		&fields%5Bpost%5D=title,content,current_user_can_view,post_file,edited_at,published_at\
		&fields%5Bmedia%5D=file_name,download_url,size_bytes"
	);
	let bytes = match client.get(&api, &[("User-Agent", BROWSER)]).await {
		Ok(bytes) => bytes,
		Err(crate::net::Error::Status(404 | 410)) => return Err(Error::Gone),
		Err(e) => return Err(e.into()),
	};
	let value: Value =
		serde_json::from_slice(&bytes).map_err(|e| Error::Host("Patreon".into(), e.to_string()))?;
	let page = post(&value);
	if page.choices.is_empty() {
		let locked = value["data"]["attributes"]["current_user_can_view"] == false;
		return Err(if locked {
			Error::Host("Patreon".into(), t!("link.patreon_locked").into_owned())
		} else {
			Error::NoFileLink(url.to_string())
		});
	}
	Ok(page)
}

fn post(value: &Value) -> Page {
	let attributes = &value["data"]["attributes"];
	let attached: Vec<&str> = value["data"]["relationships"]["attachments_media"]["data"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|m| m["id"].as_str())
		.collect();
	let mut files: Vec<(String, String, u64)> = value["included"]
		.as_array()
		.into_iter()
		.flatten()
		.filter(|m| {
			m["type"] == "media" && m["id"].as_str().is_some_and(|id| attached.contains(&id))
		})
		.filter_map(|m| {
			let a = &m["attributes"];
			let name = a["file_name"].as_str()?.to_owned();
			let link = a["download_url"].as_str()?.to_owned();
			Some((name, link, a["size_bytes"].as_u64().unwrap_or(0)))
		})
		.collect();
	// A post of the "file" kind carries its file outside the attachments.
	if let (Some(name), Some(link)) = (
		attributes["post_file"]["name"].as_str(),
		attributes["post_file"]["url"].as_str(),
	) {
		files.push((name.to_owned(), link.to_owned(), 0));
	}
	files.retain(|(name, _, _)| {
		std::path::Path::new(name)
			.extension()
			.is_some_and(|e| MOD_FILES.iter().any(|m| e.eq_ignore_ascii_case(m)))
	});

	let mut choices: Vec<Choice> = files
		.iter()
		.map(|(name, link, _)| Choice {
			key: sites::key_of(name),
			label: name.clone(),
			link: link.clone(),
			main: false,
			section: t!("link.patreon_attachments").into_owned(),
			recommended: false,
			separate: false,
			games: None,
			version: String::new(),
			// Named after its file when installed beside the post's main mod.
			title: std::path::Path::new(name)
				.file_stem()
				.map(|s| s.to_string_lossy().into_owned())
				.unwrap_or_default(),
		})
		.collect();
	if let Some(content) = attributes["content"].as_str() {
		choices.extend(sites::choices(None, content));
	}
	// With nothing else to go by, every attachment counts as recommended.
	if choices.iter().all(|c| !c.recommended) && files.len() <= 3 {
		for choice in choices.iter_mut().take(files.len()) {
			choice.recommended = true;
		}
	}
	sites::unique_keys(&mut choices);

	// A new upload changes the names or sizes; an edit of the text alone does not.
	let mut prints: Vec<String> = files.iter().map(|(n, _, s)| format!("{n}:{s}")).collect();
	prints.sort_unstable();
	let version = if prints.is_empty() {
		attributes["edited_at"]
			.as_str()
			.or_else(|| attributes["published_at"].as_str())
			.unwrap_or_default()
			.to_owned()
	} else {
		super::short_hash(&prints.concat())
	};
	Page {
		title: attributes["title"].as_str().unwrap_or_default().to_owned(),
		version,
		choices,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn finds_post_ids() {
		for text in [
			"https://www.patreon.com/posts/first-kiss-mod-176476771",
			"https://www.patreon.com/UTOPYA_cc/posts/first-kiss-mod-176476771",
			"https://www.patreon.com/posts/176476771",
		] {
			assert_eq!(
				post_id(&Url::parse(text).unwrap()).as_deref(),
				Some("176476771")
			);
		}
		assert_eq!(
			post_id(&Url::parse("https://www.patreon.com/s4viewer").unwrap()),
			None
		);
	}

	#[test]
	fn keeps_mod_attachments() {
		let value = json!({
			"data": {
				"attributes": {"title": "Sims 4 Viewer v1.625", "current_user_can_view": true, "content": null},
				"relationships": {"attachments_media": {"data": [
					{"id": "1", "type": "media"}, {"id": "2", "type": "media"}
				]}}
			},
			"included": [
				{"type": "media", "id": "1", "attributes": {"file_name": "Setup 1.625.exe", "download_url": "https://c10.patreonusercontent.com/a", "size_bytes": 5}},
				{"type": "media", "id": "2", "attributes": {"file_name": "Viewer-1.625.0-portable.rar", "download_url": "https://c10.patreonusercontent.com/b", "size_bytes": 7}},
				{"type": "media", "id": "3", "attributes": {"file_name": "25.jpg", "download_url": "https://c10.patreonusercontent.com/c", "size_bytes": 9}}
			]
		});
		let page = post(&value);
		assert_eq!(page.title, "Sims 4 Viewer v1.625");
		assert_eq!(page.choices.len(), 1);
		assert_eq!(page.choices[0].link, "https://c10.patreonusercontent.com/b");
		assert_eq!(page.choices[0].key, "viewer portable rar");
		assert!(!page.version.is_empty());
	}
}
