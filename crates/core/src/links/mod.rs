//! Mods shared through file hosts: a link becomes a list of files to download.

mod github;
mod html;
pub mod loverslab;
mod mega;
pub mod nexus;
mod patreon;
mod sites;

pub use html::{decode_entities, percent_decode};
pub use sites::{Choice, MAIN, SEPARATE};

use std::future::Future;
use std::path::{Path, PathBuf};

use reqwest::Url;
use rust_i18n::t;
use serde_json::Value;

use crate::net::{Client, Fetched};

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("{}", t!("link.not_a_link", text = .0))]
	NotALink(String),
	#[error("{}", t!("link.unsupported", what = .0))]
	Unsupported(String),
	#[error("{}", t!("link.gone"))]
	Gone,
	#[error("{}", t!("link.no_file_link", url = .0))]
	NoFileLink(String),
	#[error("{}", t!("link.not_a_file", host = .0))]
	NotAFile(String),
	#[error("{}", t!("link.host_error", host = .0, error = .1))]
	Host(String, String),
	#[error(transparent)]
	Net(#[from] crate::net::Error),
	#[error("{}", t!("err.io", path = .0.display(), source = .1))]
	Io(PathBuf, std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
	SimFileShare,
	Mega,
	GoogleDrive,
	MediaFire,
	Dropbox,
	YandexDisk,
	ModsFire,
	/// Mod sites whose pages lead to a file host.
	Synthira,
	AqxaroMods,
	/// Posts whose attachments and text lead to files.
	Patreon,
	/// A repository's latest release, or a file in it.
	GitHub,
	/// Mod pages, read through the API with the person's key.
	Nexus,
	/// Forum file pages; downloads need the person's sign-in.
	LoversLab,
	/// Any other address, tried as a plain download.
	Direct,
}

impl Host {
	pub fn label(self) -> &'static str {
		match self {
			Self::SimFileShare => "SimFileShare",
			Self::Mega => "Mega",
			Self::GoogleDrive => "Google Drive",
			Self::MediaFire => "MediaFire",
			Self::Dropbox => "Dropbox",
			Self::YandexDisk => "Yandex Disk",
			Self::ModsFire => "ModsFire",
			Self::Synthira => "Synthira",
			Self::AqxaroMods => "AqxaroMods",
			Self::Patreon => "Patreon",
			Self::GitHub => "GitHub",
			Self::Nexus => "Nexus Mods",
			Self::LoversLab => "LoversLab",
			Self::Direct => "",
		}
	}
}

/// Which host serves `text`, or `None` when it is not a web address.
pub fn host_of(text: &str) -> Option<Host> {
	if nexus::parse_nxm(text).is_some() {
		return Some(Host::Nexus);
	}
	let url = parse(text).ok()?;
	let host = url.host_str()?.trim_start_matches("www.").to_lowercase();
	let host = match host.as_str() {
		"simfileshare.net" | "cdn.simfileshare.net" => Host::SimFileShare,
		"mega.nz" | "mega.co.nz" | "mega.io" => Host::Mega,
		"drive.google.com" | "docs.google.com" | "drive.usercontent.google.com" => {
			Host::GoogleDrive
		}
		"mediafire.com" => Host::MediaFire,
		"dropbox.com" | "dl.dropbox.com" | "dl.dropboxusercontent.com" => Host::Dropbox,
		"yadi.sk" => Host::YandexDisk,
		"modsfire.com" => Host::ModsFire,
		"synthira.ru" => Host::Synthira,
		"aqxaromods.com" => Host::AqxaroMods,
		"patreon.com" => Host::Patreon,
		"github.com" => Host::GitHub,
		"nexusmods.com" => Host::Nexus,
		"loverslab.com" => Host::LoversLab,
		h if h.starts_with("disk.yandex.") || h.starts_with("disk.360.yandex.") => Host::YandexDisk,
		_ => Host::Direct,
	};
	Some(host)
}

fn parse(text: &str) -> Result<Url> {
	let text = text.trim();
	let url = Url::parse(text).map_err(|_| Error::NotALink(text.to_owned()))?;
	if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
		return Err(Error::NotALink(text.to_owned()));
	}
	Ok(url)
}

/// One file behind a link.
#[derive(Debug, Clone)]
pub struct Remote {
	url: String,
	/// Where it goes inside the download folder; the server's name when empty.
	path: PathBuf,
	pub size: Option<u64>,
	how: How,
}

impl Remote {
	pub fn name(&self) -> String {
		self.path
			.file_name()
			.map(|n| n.to_string_lossy().into_owned())
			.unwrap_or_default()
	}
}

#[derive(Debug, Clone)]
enum How {
	Plain,
	GoogleDrive,
	Mega(mega::FileKey),
	/// The file page has to be opened first in the same session.
	ModsFire(String),
}

/// What a link points to.
#[derive(Debug, Clone)]
pub struct Resolved {
	pub host: Host,
	/// The file or folder name, used as the mod's name.
	pub title: String,
	pub files: Vec<Remote>,
	/// Changes when the author uploads a new file, if the host tells; empty otherwise.
	pub version: String,
}

/// What to download for a link: known, or one of several the person picks first.
#[derive(Debug, Clone)]
pub enum Plan {
	Go(Target),
	Choose { title: String, choices: Vec<Choice> },
}

#[derive(Debug, Clone)]
pub struct Target {
	link: String,
	/// The mod site the link came from, with the name and version its page shows.
	page: Option<(Host, String, String)>,
	/// The [`Choice::key`] taken from a page with several files, to take the same next time.
	pub pick: Option<String>,
	/// The link to keep for updates when it differs from the one given, such as the mod
	/// page behind a one-time nxm link.
	pub source: Option<String>,
}

/// Reads a mod site's page to see which file to take; other links go straight through.
pub async fn plan(client: &Client, text: &str, pick: Option<&str>) -> Result<Plan> {
	if let Some(nxm) = nexus::parse_nxm(text) {
		let (title, version, _) = nexus::describe(client, &nxm).await?;
		let pick = nexus::pick_of(client, nxm.mod_id, nxm.file_id).await?;
		return Ok(Plan::Go(Target {
			link: text.trim().to_owned(),
			page: Some((Host::Nexus, title, version)),
			pick,
			source: Some(nexus::page_url(nxm.mod_id)),
		}));
	}
	let url = parse(text)?;
	let host = host_of(text).unwrap_or(Host::Direct);
	let is_page = match host {
		Host::Synthira | Host::AqxaroMods | Host::Patreon => true,
		Host::GitHub => github::repo(&url).is_some(),
		Host::Nexus => nexus::ids(&url).is_some(),
		Host::LoversLab => loverslab::is_file_page(&url) && query(&url, "do").is_none(),
		_ => false,
	};
	if !is_page {
		return Ok(Plan::Go(Target {
			link: url.to_string(),
			page: None,
			pick: None,
			source: None,
		}));
	}
	let page = match host {
		Host::Patreon => patreon::read(client, &url).await?,
		Host::GitHub => github::read(client, &url).await?,
		Host::Nexus => nexus::read(client, &url).await?,
		Host::LoversLab => loverslab::read(client, &url).await?,
		_ => sites::read(client, &url, host).await?,
	};
	// A Nexus link naming a file takes that file; the page without it is what gets kept.
	let named_file = match (host, pick) {
		(Host::Nexus, None) => nexus::ids(&url)
			.and_then(|(_, file)| file)
			.and_then(|file| {
				page.choices
					.iter()
					.find(|c| c.link.ends_with(&format!("file_id={file}")))
			})
			.map(|c| c.key.clone()),
		_ => None,
	};
	let pick = pick.or(named_file.as_deref());
	let source = match host {
		Host::Nexus => nexus::ids(&url).map(|(id, _)| nexus::page_url(id)),
		_ => None,
	};
	// A pick may ask for its file as a mod of its own.
	let (separate, wanted) = match pick.and_then(|p| p.strip_prefix(SEPARATE)) {
		Some(rest) => (true, Some(rest)),
		None => (false, pick),
	};
	let chosen = match (page.choices.as_slice(), wanted) {
		([only], None) => Some(only),
		(choices, Some(wanted)) => choices.iter().find(|c| c.key == wanted),
		_ => None,
	};
	let Some(choice) = chosen else {
		return Ok(Plan::Choose {
			title: page.title,
			choices: page.choices,
		});
	};
	let pick = match (separate, page.choices.len()) {
		(true, _) => Some(format!("{SEPARATE}{}", choice.key)),
		(false, 1) => None,
		(false, _) => Some(choice.key.clone()),
	};
	let title = if separate && !choice.title.is_empty() {
		choice.title.clone()
	} else {
		page.title
	};
	// The page's version is about its download button, not the other files.
	let version = if separate {
		String::new()
	} else if !choice.version.is_empty() {
		choice.version.clone()
	} else if choice.main {
		page.version
	} else {
		String::new()
	};
	Ok(Plan::Go(Target {
		link: choice.link.clone(),
		page: Some((host, title, version)),
		pick,
		source,
	}))
}

/// The version label the link shows now, without downloading anything; empty when the
/// host does not tell. `None` when a page no longer has the file picked before.
pub async fn latest_version(
	client: &Client,
	text: &str,
	pick: Option<&str>,
) -> Result<Option<String>> {
	let target = match plan(client, text, pick).await? {
		Plan::Choose { .. } => return Ok(None),
		Plan::Go(target) => target,
	};
	if let Some((_, _, version)) = &target.page
		&& !version.is_empty()
	{
		return Ok(Some(version.clone()));
	}
	Ok(Some(resolve(client, &target).await?.version))
}

/// Finds out which files the target points to without downloading them.
pub async fn resolve(client: &Client, target: &Target) -> Result<Resolved> {
	let url = match nexus::parse_nxm(&target.link) {
		Some(_) => Url::parse(&target.link).map_err(|_| Error::NotALink(target.link.clone()))?,
		None => parse(&target.link)?,
	};
	let host = host_of(&target.link).unwrap_or(Host::Direct);
	let mut resolved = resolve_file(client, &url, host).await?;
	if let Some((site, title, version)) = &target.page {
		if !title.is_empty() {
			resolved.title = title.clone();
		}
		if !version.is_empty() {
			resolved.version = version.clone();
		}
		resolved.host = *site;
	}
	Ok(resolved)
}

async fn resolve_file(client: &Client, url: &Url, host: Host) -> Result<Resolved> {
	if host == Host::Nexus {
		return nexus_file(client, url).await;
	}
	let url = url.clone();
	let mut resolved = match host {
		Host::SimFileShare => simfileshare(client, &url).await?,
		Host::Mega => mega::resolve(client, &url).await?,
		Host::GoogleDrive => google_drive(&url)?,
		Host::MediaFire => mediafire(client, &url).await?,
		Host::Dropbox => dropbox(&url),
		Host::YandexDisk => yandex(client, &url).await?,
		Host::ModsFire => modsfire(client, &url).await?,
		// Site pages never lead to other site pages.
		Host::Synthira | Host::AqxaroMods | Host::Patreon | Host::Nexus => {
			return Err(Error::Unsupported(url.to_string()));
		}
		// Repository pages went through `plan`; what is left is a file.
		// A download link of a file page; the sign-in cookies go along.
		Host::LoversLab | Host::GitHub | Host::Direct => {
			let url = github::raw_link(&url);
			Resolved {
				host,
				title: last_segment(&url).unwrap_or_default(),
				files: vec![plain(url.to_string(), "")],
				version: String::new(),
			}
		}
	};
	resolved.host = host;
	if resolved.files.is_empty() {
		return Err(Error::Gone);
	}
	Ok(resolved)
}

/// A file from a Nexus page link or an nxm link.
async fn nexus_file(client: &Client, url: &Url) -> Result<Resolved> {
	let nxm = nexus::parse_nxm(url.as_str());
	let (mod_id, file_id) = match &nxm {
		Some(nxm) => (nxm.mod_id, nxm.file_id),
		None => match nexus::ids(url) {
			Some((mod_id, Some(file_id))) => (mod_id, file_id),
			_ => return Err(Error::Unsupported(url.to_string())),
		},
	};
	let link = nexus::download_url(client, mod_id, file_id, nxm.as_ref()).await?;
	let name = Url::parse(&link)
		.ok()
		.and_then(|u| last_segment(&u))
		.unwrap_or_default();
	Ok(Resolved {
		host: Host::Nexus,
		title: String::new(),
		files: vec![plain(link, &name)],
		version: String::new(),
	})
}

/// Downloads one file into `dir`; returns where it landed.
pub async fn fetch(
	client: &Client,
	remote: &Remote,
	dir: &Path,
	on_progress: impl FnMut(u64, Option<u64>),
	cancel: impl Future<Output = ()>,
) -> Result<PathBuf> {
	let target = |fetched: &Fetched| {
		let name = if remote.path.as_os_str().is_empty() {
			PathBuf::from(safe_name(&fetched.name))
		} else {
			remote.path.clone()
		};
		dir.join(name)
	};
	match &remote.how {
		How::Plain => {
			let (path, fetched) = client
				.download_to(&remote.url, &[], target, |_| {}, on_progress, cancel)
				.await?;
			if fetched.html {
				let _ = std::fs::remove_file(&path);
				return Err(Error::NotAFile(host_name(&remote.url)));
			}
			Ok(path)
		}
		How::ModsFire(id) => {
			let page_url = format!("https://modsfire.com/{id}");
			page(client, &page_url).await?;
			// The storage server answers 403 without a Referer from the site.
			let (path, fetched) = client
				.download_to(
					&format!("https://modsfire.com/d/{id}"),
					&[("Referer", page_url.as_str()), ("User-Agent", BROWSER)],
					target,
					|_| {},
					on_progress,
					cancel,
				)
				.await?;
			if fetched.html {
				let _ = std::fs::remove_file(&path);
				return Err(Error::NotAFile("ModsFire".into()));
			}
			Ok(path)
		}
		How::GoogleDrive => google_drive_fetch(client, remote, target, on_progress, cancel).await,
		How::Mega(key) => {
			let url = mega::download_url(client, key).await?;
			let mut cipher = key.stream();
			let (path, _) = client
				.download_to(
					&url,
					&[],
					target,
					move |chunk| cipher.apply(chunk),
					on_progress,
					cancel,
				)
				.await?;
			Ok(path)
		}
	}
}

fn plain(url: String, path: &str) -> Remote {
	Remote {
		url,
		path: PathBuf::from(safe_name(path)),
		size: None,
		how: How::Plain,
	}
}

/// A file name that stays inside its folder.
fn safe_name(name: &str) -> String {
	let name: String = name
		.chars()
		.map(|c| {
			if c == '/' || c == '\\' || c.is_control() {
				'_'
			} else {
				c
			}
		})
		.collect();
	let name = name.trim().trim_start_matches('.');
	name.to_owned()
}

fn last_segment(url: &Url) -> Option<String> {
	url.path_segments()?
		.rev()
		.find(|s| !s.is_empty())
		.map(html::percent_decode)
}

fn host_name(url: &str) -> String {
	Url::parse(url)
		.ok()
		.and_then(|u| u.host_str().map(str::to_owned))
		.unwrap_or_default()
}

fn segments(url: &Url) -> Vec<String> {
	url.path_segments()
		.map(|s| s.filter(|s| !s.is_empty()).map(str::to_owned).collect())
		.unwrap_or_default()
}

fn query(url: &Url, key: &str) -> Option<String> {
	url.query_pairs()
		.find(|(k, _)| k == key)
		.map(|(_, v)| v.into_owned())
}

async fn json(client: &Client, url: &str) -> Result<Value> {
	let bytes = client.get(url, &[]).await?;
	serde_json::from_slice(&bytes).map_err(|e| Error::Host(host_name(url), e.to_string()))
}

async fn page(client: &Client, url: &str) -> Result<String> {
	match client.get(url, &[("User-Agent", BROWSER)]).await {
		Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
		Err(crate::net::Error::Status(404 | 410)) => Err(Error::Gone),
		Err(e) => Err(e.into()),
	}
}

/// Some hosts send a different page to programs.
const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

// SimFileShare

async fn simfileshare(client: &Client, url: &Url) -> Result<Resolved> {
	let parts = segments(url);
	let id = parts
		.get(1)
		.filter(|id| id.bytes().all(|b| b.is_ascii_digit()));
	match (parts.first().map(String::as_str), id) {
		(Some("download"), Some(id)) => {
			let html = page(client, &format!("https://simfileshare.net/download/{id}/")).await?;
			// The heading reads "name.rar (384.2 MB)".
			let heading = html::inner_after(&html, "<h3", "</h3>").unwrap_or_default();
			let name = heading
				.rsplit_once(" (")
				.map_or(heading.as_str(), |(name, _)| name)
				.to_owned();
			let version =
				html::inner_after(&html, "Updated:</th><td>", "</td>").unwrap_or_default();
			Ok(Resolved {
				host: Host::SimFileShare,
				title: stem(&name),
				files: vec![plain(
					format!("https://simfileshare.net/download/{id}/?dl"),
					&name,
				)],
				version,
			})
		}
		(Some("folder"), Some(id)) => {
			let html = page(client, &format!("https://simfileshare.net/folder/{id}/")).await?;
			let title = html::inner_after(&html, "<h4>", "</h4>")
				.map(|t| t.trim_start_matches("Folder:").trim().to_owned())
				.unwrap_or_else(|| format!("SimFileShare {id}"));
			let mut files = Vec::new();
			for (href, text) in html::links(&html) {
				let Some(file_id) = href
					.strip_prefix("/download/")
					.map(|rest| rest.trim_end_matches('/'))
					.filter(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
				else {
					continue;
				};
				let url = format!("https://simfileshare.net/download/{file_id}/?dl");
				if files.iter().all(|f: &Remote| f.url != url) {
					files.push(plain(url, &text));
				}
			}
			// A new upload gets a new id, so the set of ids is the folder's version.
			let mut ids: Vec<&str> = files.iter().map(|f| f.url.as_str()).collect();
			ids.sort_unstable();
			Ok(Resolved {
				host: Host::SimFileShare,
				title,
				version: short_hash(&ids.join(",")),
				files,
			})
		}
		_ => Err(Error::Unsupported(url.to_string())),
	}
}

fn stem(name: &str) -> String {
	Path::new(name)
		.file_stem()
		.map_or_else(|| name.to_owned(), |s| s.to_string_lossy().into_owned())
}

// Google Drive

fn google_drive(url: &Url) -> Result<Resolved> {
	let parts = segments(url);
	if parts.iter().any(|p| p == "folders") {
		return Err(Error::Unsupported(t!("link.drive_folder").into_owned()));
	}
	let id = parts
		.iter()
		.position(|p| p == "d")
		.and_then(|ix| parts.get(ix + 1).cloned())
		.or_else(|| query(url, "id"))
		.ok_or_else(|| Error::Unsupported(url.to_string()))?;
	Ok(Resolved {
		host: Host::GoogleDrive,
		title: String::new(),
		files: vec![Remote {
			url: format!(
				"https://drive.usercontent.google.com/download?id={id}&export=download&confirm=t"
			),
			path: PathBuf::new(),
			size: None,
			how: How::GoogleDrive,
		}],
		version: String::new(),
	})
}

/// A big file first gets a "can't scan for viruses" page with a form that leads to it.
async fn google_drive_fetch(
	client: &Client,
	remote: &Remote,
	target: impl Fn(&Fetched) -> PathBuf,
	mut on_progress: impl FnMut(u64, Option<u64>),
	cancel: impl Future<Output = ()>,
) -> Result<PathBuf> {
	tokio::pin!(cancel);
	let mut url = remote.url.clone();
	for _ in 0..2 {
		let (path, fetched) = client
			.download_to(&url, &[], &target, |_| {}, &mut on_progress, &mut cancel)
			.await?;
		if !fetched.html {
			return Ok(path);
		}
		let text = std::fs::read_to_string(&path).unwrap_or_default();
		let _ = std::fs::remove_file(&path);
		match html::form(&text, "download-form") {
			Some(next) => url = next,
			None if text.contains("ServiceLogin") || text.contains("accounts.google.com") => {
				return Err(Error::Host(
					"Google Drive".into(),
					t!("link.drive_private").into_owned(),
				));
			}
			None => return Err(Error::NotAFile("Google Drive".into())),
		}
	}
	Err(Error::NotAFile("Google Drive".into()))
}

// MediaFire

async fn mediafire(client: &Client, url: &Url) -> Result<Resolved> {
	let parts = segments(url);
	let key_after = |word: &str| {
		parts
			.iter()
			.position(|p| p == word)
			.and_then(|ix| parts.get(ix + 1).cloned())
	};
	if let Some(folder) = key_after("folder") {
		let title = mediafire_folder_name(client, &folder)
			.await
			.unwrap_or_else(|| format!("MediaFire {folder}"));
		let mut files = Vec::new();
		let mut hashes = Vec::new();
		mediafire_folder(client, &folder, Path::new(""), 0, &mut files, &mut hashes).await?;
		hashes.sort_unstable();
		return Ok(Resolved {
			host: Host::MediaFire,
			title,
			files,
			version: short_hash(&hashes.concat()),
		});
	}
	let key = key_after("file")
		.or_else(|| key_after("file_premium"))
		.or_else(|| key_after("download"))
		.or_else(|| key_after("view"))
		.or_else(|| url.query().filter(|q| !q.contains('=')).map(str::to_owned))
		.ok_or_else(|| Error::Unsupported(url.to_string()))?;
	let (remote, hash) = mediafire_file(client, &key, Path::new("")).await?;
	Ok(Resolved {
		host: Host::MediaFire,
		title: stem(&remote.name()),
		files: vec![remote],
		version: short_hash(&hash),
	})
}

const MEDIAFIRE_API: &str = "https://www.mediafire.com/api/1.5";

fn mediafire_check(value: &Value) -> Result<&Value> {
	let response = &value["response"];
	if response["result"] == "Success" {
		return Ok(response);
	}
	match response["error"].as_i64() {
		Some(110 | 112 | 113 | 114) => Err(Error::Gone),
		_ => Err(Error::Host(
			"MediaFire".into(),
			response["message"].as_str().unwrap_or_default().to_owned(),
		)),
	}
}

async fn mediafire_file(client: &Client, key: &str, dir: &Path) -> Result<(Remote, String)> {
	let info = json(
		client,
		&format!("{MEDIAFIRE_API}/file/get_info.php?quick_key={key}&response_format=json"),
	)
	.await?;
	let info = &mediafire_check(&info)?["file_info"];
	let name = info["filename"].as_str().unwrap_or(key).to_owned();
	let size = info["size"].as_str().and_then(|s| s.parse().ok());
	let hash = info["hash"].as_str().unwrap_or_default().to_owned();
	// The direct link is only on the page, and it expires.
	let html = page(
		client,
		&format!("https://www.mediafire.com/file/{key}/file"),
	)
	.await?;
	let link = html::tag_with(&html, "id=\"downloadButton\"")
		.and_then(|tag| html::attr(&tag, "href"))
		.filter(|href| href.starts_with("http"))
		.ok_or_else(|| Error::NotAFile("MediaFire".into()))?;
	let mut remote = plain(link, "");
	remote.path = dir.join(safe_name(&name));
	remote.size = size;
	Ok((remote, hash))
}

async fn mediafire_folder_name(client: &Client, key: &str) -> Option<String> {
	let info = json(
		client,
		&format!("{MEDIAFIRE_API}/folder/get_info.php?folder_key={key}&response_format=json"),
	)
	.await
	.ok()?;
	info["response"]["folder_info"]["name"]
		.as_str()
		.map(str::to_owned)
}

/// Subfolders deeper than this are left out.
const MAX_FOLDER_DEPTH: usize = 4;

async fn mediafire_folder(
	client: &Client,
	key: &str,
	dir: &Path,
	depth: usize,
	files: &mut Vec<Remote>,
	hashes: &mut Vec<String>,
) -> Result<()> {
	for chunk in 1.. {
		let list = json(
			client,
			&format!(
				"{MEDIAFIRE_API}/folder/get_content.php?folder_key={key}&content_type=files&chunk={chunk}&response_format=json"
			),
		)
		.await?;
		let content = &mediafire_check(&list)?["folder_content"];
		for file in content["files"].as_array().into_iter().flatten() {
			if let Some(quick) = file["quickkey"].as_str() {
				let (remote, hash) = mediafire_file(client, quick, dir).await?;
				files.push(remote);
				hashes.push(hash);
			}
		}
		if content["more_chunks"] != "yes" {
			break;
		}
	}
	if depth >= MAX_FOLDER_DEPTH {
		return Ok(());
	}
	let list = json(
		client,
		&format!(
			"{MEDIAFIRE_API}/folder/get_content.php?folder_key={key}&content_type=folders&response_format=json"
		),
	)
	.await?;
	let content = &mediafire_check(&list)?["folder_content"];
	for folder in content["folders"].as_array().into_iter().flatten() {
		if let (Some(sub), Some(name)) = (folder["folderkey"].as_str(), folder["name"].as_str()) {
			let dir = dir.join(safe_name(name));
			Box::pin(mediafire_folder(
				client,
				sub,
				&dir,
				depth + 1,
				files,
				hashes,
			))
			.await?;
		}
	}
	Ok(())
}

fn short_hash(text: &str) -> String {
	use sha2::{Digest, Sha256};
	if text.is_empty() {
		return String::new();
	}
	let digest = Sha256::digest(text.as_bytes());
	digest[..6].iter().map(|b| format!("{b:02x}")).collect()
}

// Dropbox

fn dropbox(url: &Url) -> Resolved {
	let mut direct = url.clone();
	let pairs: Vec<(String, String)> = url
		.query_pairs()
		.filter(|(k, _)| k != "dl" && k != "raw")
		.map(|(k, v)| (k.into_owned(), v.into_owned()))
		.collect();
	direct
		.query_pairs_mut()
		.clear()
		.extend_pairs(pairs)
		.append_pair("dl", "1");
	let parts = segments(url);
	// Files end in their name; a shared folder downloads as a zip.
	let folder =
		parts.first().is_some_and(|p| p == "sh") || parts.get(1).is_some_and(|p| p == "fo");
	let title = if folder {
		String::new()
	} else {
		last_segment(url).map(|n| stem(&n)).unwrap_or_default()
	};
	Resolved {
		host: Host::Dropbox,
		title,
		files: vec![plain(direct.to_string(), "")],
		version: String::new(),
	}
}

// Yandex Disk

const YANDEX_API: &str = "https://cloud-api.yandex.net/v1/disk/public/resources";

async fn yandex(client: &Client, url: &Url) -> Result<Resolved> {
	let key = url.as_str();
	let encoded = html::percent_encode(key);
	let meta = match client
		.get(&format!("{YANDEX_API}?public_key={encoded}&limit=0"), &[])
		.await
	{
		Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
			.map_err(|e| Error::Host("Yandex Disk".into(), e.to_string()))?,
		Err(crate::net::Error::Status(404)) => return Err(Error::Gone),
		Err(e) => return Err(e.into()),
	};
	let link = json(
		client,
		&format!("{YANDEX_API}/download?public_key={encoded}"),
	)
	.await?;
	let href = link["href"]
		.as_str()
		.ok_or_else(|| Error::NotAFile("Yandex Disk".into()))?
		.to_owned();
	let name = meta["name"].as_str().unwrap_or("Yandex Disk").to_owned();
	let folder = meta["type"] == "dir";
	let version = meta["sha256"]
		.as_str()
		.map(|h| h.chars().take(12).collect())
		.or_else(|| meta["modified"].as_str().map(str::to_owned))
		.unwrap_or_default();
	let mut remote = plain(href, if folder { "" } else { &name });
	remote.size = meta["size"].as_u64();
	Ok(Resolved {
		host: Host::YandexDisk,
		title: if folder { name } else { stem(&name) },
		files: vec![remote],
		version,
	})
}

// ModsFire

/// Links look like "/ID", "/download/ID/xxxxx" or "/d/ID".
fn modsfire_id(url: &Url) -> Option<String> {
	let parts = segments(url);
	let id = match parts.first().map(String::as_str) {
		Some("download" | "d") => parts.get(1)?,
		_ => parts.first()?,
	};
	(id.len() >= 8 && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| id.clone())
}

async fn modsfire(client: &Client, url: &Url) -> Result<Resolved> {
	let id = modsfire_id(url).ok_or_else(|| Error::Unsupported(url.to_string()))?;
	let html = page(client, &format!("https://modsfire.com/{id}")).await?;
	let name = html::inner_after(&html, "<h3>", "</h3>").unwrap_or_default();
	if name.is_empty() {
		return Err(Error::Gone);
	}
	Ok(Resolved {
		host: Host::ModsFire,
		title: stem(&name),
		files: vec![Remote {
			url: String::new(),
			path: PathBuf::from(safe_name(&name)),
			size: None,
			how: How::ModsFire(id),
		}],
		version: String::new(),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn knows_hosts() {
		let cases = [
			(
				"https://simfileshare.net/download/1000000/",
				Host::SimFileShare,
			),
			("https://mega.nz/file/QtgTRIgL#Bd33", Host::Mega),
			(
				"https://drive.google.com/file/d/abc/view",
				Host::GoogleDrive,
			),
			(
				"https://www.mediafire.com/file/v024/a.package/file",
				Host::MediaFire,
			),
			("https://www.dropbox.com/scl/fi/x/a.zip?dl=0", Host::Dropbox),
			("https://disk.yandex.ru/d/abc", Host::YandexDisk),
			("https://yadi.sk/d/abc", Host::YandexDisk),
			("https://modsfire.com/x4AzgBk091br03c", Host::ModsFire),
			("https://example.com/mod.zip", Host::Direct),
		];
		for (text, host) in cases {
			assert_eq!(host_of(text), Some(host), "{text}");
		}
		assert_eq!(host_of("not a link"), None);
		assert_eq!(host_of("ftp://example.com/a.zip"), None);
	}

	#[test]
	fn dropbox_links_download() {
		let url = Url::parse("https://www.dropbox.com/scl/fi/x/Mod.zip?rlkey=k&dl=0").unwrap();
		let resolved = dropbox(&url);
		assert_eq!(resolved.title, "Mod");
		assert_eq!(
			resolved.files[0].url,
			"https://www.dropbox.com/scl/fi/x/Mod.zip?rlkey=k&dl=1"
		);
	}

	#[test]
	fn drive_ids() {
		for text in [
			"https://drive.google.com/file/d/ID1/view?usp=sharing",
			"https://drive.google.com/open?id=ID1",
			"https://drive.google.com/uc?id=ID1&export=download",
		] {
			let resolved = google_drive(&Url::parse(text).unwrap()).unwrap();
			assert!(resolved.files[0].url.contains("id=ID1&"), "{text}");
		}
		let folder = Url::parse("https://drive.google.com/drive/folders/X").unwrap();
		assert!(google_drive(&folder).is_err());
	}

	#[test]
	fn modsfire_ids() {
		for text in [
			"https://modsfire.com/x4AzgBk091br03c",
			"https://modsfire.com/download/x4AzgBk091br03c/415a2",
			"https://modsfire.com/d/x4AzgBk091br03c",
		] {
			let url = Url::parse(text).unwrap();
			assert_eq!(modsfire_id(&url).as_deref(), Some("x4AzgBk091br03c"));
		}
		assert_eq!(
			modsfire_id(&Url::parse("https://modsfire.com/points").unwrap()),
			None
		);
	}

	#[test]
	fn names_stay_inside() {
		assert_eq!(safe_name("../a/b.zip"), "_a_b.zip");
		assert_eq!(safe_name(" .hidden "), "hidden");
	}
}
