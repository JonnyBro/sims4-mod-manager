//! LoversLab downloads: the file page is open to all, its files only to signed-in members.
//!
//! The sign-in comes from the browser's cookies, like Patreon's. Without it the download
//! link answers 403.

use reqwest::Url;
use rust_i18n::t;
use serde_json::Value;

use super::sites::{self, Choice, Page};
use super::{BROWSER, Error, Result, html};
use crate::net::Client;

/// The cookies of a "remember me" sign-in; the forum makes a session from them.
pub const COOKIES: [&str; 3] = ["ips4_member_id", "ips4_login_key", "ips4_device_key"];

pub fn is_file_page(url: &Url) -> bool {
	let parts = super::segments(url);
	matches!(parts.as_slice(), [files, file, id, ..] if files == "files" && file == "file"
		&& id.split('-').next().is_some_and(|n| n.parse::<u64>().is_ok()))
}

pub(super) async fn read(client: &Client, url: &Url) -> Result<Page> {
	let text = super::page(client, url.as_str()).await?;
	let about = about(&text).ok_or_else(|| Error::NoFileLink(url.to_string()))?;
	let download = match client
		.page_or_file(&about.download, &[("User-Agent", BROWSER)])
		.await
	{
		Ok(page) => page,
		Err(crate::net::Error::Status(401 | 403)) => {
			return Err(Error::Host(
				"LoversLab".into(),
				t!("link.loverslab_login").into_owned(),
			));
		}
		Err(crate::net::Error::Status(404 | 410)) => return Err(Error::Gone),
		Err(e) => return Err(e.into()),
	};
	let choices = match download {
		// A single file comes straight away.
		None => vec![choice(&about.title, &about.download, &about.version)],
		Some(page) => files(&page, &about.version),
	};
	if choices.is_empty() {
		return Err(Error::NoFileLink(url.to_string()));
	}
	Ok(Page {
		title: about.title,
		version: about.version,
		choices,
	})
}

struct About {
	title: String,
	version: String,
	download: String,
}

/// The page's own description for search engines, which is steadier than its markup.
fn about(page: &str) -> Option<About> {
	let mut rest = page;
	while let Some(at) = rest.find("application/ld+json") {
		rest = &rest[at..];
		let start = rest.find('>')? + 1;
		let end = rest.find("</script>")?;
		let block = &rest[start..end];
		rest = &rest[end..];
		let Ok(value) = serde_json::from_str::<Value>(block) else {
			continue;
		};
		let Some(download) = value["downloadUrl"].as_str() else {
			continue;
		};
		let text = |key: &str| html::decode_entities(value[key].as_str().unwrap_or_default());
		return Some(About {
			title: text("name"),
			version: text("softwareVersion"),
			download: download.to_owned(),
		});
	}
	None
}

/// A file page with several files lists each with its own download button.
fn files(page: &str, version: &str) -> Vec<Choice> {
	let mut choices = Vec::new();
	for item in page.split("ipsDataItem_title").skip(1) {
		let name = html::inner_after(item, ">", "</h4>").unwrap_or_default();
		let link = html::links(item)
			.into_iter()
			.map(|(href, _)| href)
			.find(|href| href.contains("do=download") && href.contains("r="));
		if let Some(link) = link {
			choices.push(choice(&name, &link, version));
		}
	}
	if choices.is_empty() {
		// One file behind a confirmation page, such as the site's terms.
		let link = html::links(page)
			.into_iter()
			.map(|(href, _)| href)
			.find(|href| href.contains("do=download") && href.contains("confirm=1"));
		if let Some(link) = link {
			choices.push(choice("", &link, version));
		}
	}
	let several = choices.len() > 1;
	for choice in &mut choices {
		choice.recommended = !several;
	}
	sites::unique_keys(&mut choices);
	choices
}

fn choice(name: &str, link: &str, version: &str) -> Choice {
	let name = name.trim();
	Choice {
		key: sites::key_of(name),
		label: name.to_owned(),
		link: link.to_owned(),
		main: false,
		section: t!("link.loverslab_files").into_owned(),
		recommended: true,
		separate: sites::is_separate_label(&name.to_lowercase()),
		games: sites::game_range(name),
		title: std::path::Path::new(name)
			.file_stem()
			.map(|s| s.to_string_lossy().into_owned())
			.unwrap_or_default(),
		version: version.to_owned(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn knows_file_pages() {
		let url = |t: &str| Url::parse(t).unwrap();
		assert!(is_file_page(&url(
			"https://www.loverslab.com/files/file/11648-grey-user-gag-equip-v3/"
		)));
		assert!(is_file_page(&url(
			"https://www.loverslab.com/files/file/11648-grey/?tab=comments"
		)));
		assert!(!is_file_page(&url(
			"https://www.loverslab.com/files/category/225-sex-effects/"
		)));
	}

	#[test]
	fn reads_pages() {
		let page = r#"<script type='application/ld+json'>
{"@type": "WebApplication", "name": "Grey &amp; Gag", "softwareVersion": "V3",
 "downloadUrl": "https://www.loverslab.com/files/file/11648-grey/?do=download"}
</script>"#;
		let about = about(page).unwrap();
		assert_eq!(about.title, "Grey & Gag");
		assert_eq!(about.version, "V3");
		assert!(about.download.ends_with("?do=download"));

		let list = r#"<ul class="ipsDataList">
<li class="ipsDataItem"><div class="ipsDataItem_main">
<h4 class="ipsDataItem_title ipsContained_container"><span class="ipsType_break ipsContained">Mod_v1.2.zip</span></h4>
</div><div><a href="https://www.loverslab.com/files/file/1-m/?do=download&amp;r=10&amp;confirm=1&amp;t=1&amp;csrfKey=abc" class="ipsButton">Download</a></div></li>
<li class="ipsDataItem"><div class="ipsDataItem_main">
<h4 class="ipsDataItem_title ipsContained_container"><span class="ipsType_break ipsContained">Russian translation.zip</span></h4>
</div><div><a href="https://www.loverslab.com/files/file/1-m/?do=download&amp;r=11&amp;confirm=1&amp;t=1&amp;csrfKey=abc" class="ipsButton">Download</a></div></li>
</ul>"#;
		let choices = files(list, "1.2");
		assert_eq!(choices.len(), 2);
		assert_eq!(choices[0].label, "Mod_v1.2.zip");
		assert!(choices[0].link.contains("&r=10&"));
		assert_eq!(choices[1].version, "1.2");
		assert!(!choices[0].recommended);
	}
}
