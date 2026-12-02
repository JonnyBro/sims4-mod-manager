//! Mod sites that publish a page per mod with a button leading to a file host.

use reqwest::Url;

use super::{Error, Host, Result, host_of, html};
use crate::net::Client;

pub(super) struct Page {
	pub title: String,
	pub version: String,
	/// The site's own download button first, if it leads to a file host.
	pub choices: Vec<Choice>,
}

/// One file the page links to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
	/// Stays the same when the author uploads a new version, so a pick can be remembered.
	pub key: String,
	/// What the page says next to the link.
	pub label: String,
	pub link: String,
	/// The site's download button.
	pub main: bool,
	/// The heading the link sits under, such as "Translations"; empty for the button.
	pub section: String,
	/// The button and links the page marks as the latest.
	pub recommended: bool,
	/// Looks like a file of its own, such as a translation or an add-on, rather than a
	/// version of the mod.
	pub separate: bool,
	/// Game versions the line names, as the middle number: "1.123-1.128" gives 123 to 128.
	pub games: Option<(u32, u32)>,
	/// The name for the library when installed as a mod of its own.
	pub title: String,
	/// The file's own version, where the site gives one.
	pub version: String,
}

/// The key of the site's download button.
pub const MAIN: &str = "main";

/// Starts a pick installed as a mod of its own instead of replacing the page's mod.
pub const SEPARATE: &str = "extra:";

pub(super) async fn read(client: &Client, url: &Url, host: Host) -> Result<Page> {
	let text = super::page(client, url.as_str()).await?;
	let page = match host {
		Host::Synthira => synthira(&text),
		Host::AqxaroMods => aqxaromods(&text),
		_ => return Err(Error::Unsupported(url.to_string())),
	};
	if page.choices.is_empty() {
		return Err(Error::NoFileLink(url.to_string()));
	}
	Ok(page)
}

/// A link the manager can download from; a site's referral link is not one.
fn is_file_link(link: &str) -> bool {
	match host_of(link) {
		None
		| Some(
			Host::Direct | Host::Synthira | Host::AqxaroMods | Host::Patreon | Host::LoversLab,
		) => false,
		// A repository on a mod page is usually something the mod needs, not its file.
		Some(Host::GitHub) => Url::parse(link)
			.ok()
			.is_some_and(|url| super::github::repo(&url).is_none()),
		Some(Host::ModsFire) => Url::parse(link)
			.ok()
			.and_then(|url| super::modsfire_id(&url))
			.is_some(),
		Some(_) => true,
	}
}

fn synthira(text: &str) -> Page {
	let main = html::tag_with(text, "class=\"sxfs-download-btn\"")
		.and_then(|tag| html::attr(&tag, "href"))
		.filter(|link| is_file_link(link));
	let body = between(
		text,
		"sxfs-article-body",
		"<section class=\"sxfs-download\"",
	);
	Page {
		title: html::inner_after(text, "<h1 itemprop=\"name\">", "</h1>")
			.or_else(|| og_title(text))
			.unwrap_or_default(),
		version: html::inner_after(text, "<b itemprop=\"version\">", "</b>").unwrap_or_default(),
		choices: choices(main, body),
	}
}

/// The main button may lead to Boosty or Patreon; a mirror on a file host stands in then.
fn aqxaromods(text: &str) -> Page {
	let buttons = tags_with(text, "class=\"mod-btn mod-btn-");
	let main = buttons
		.iter()
		.filter(|tag| tag.contains("mod-btn-primary"))
		.chain(
			buttons
				.iter()
				.filter(|tag| !tag.contains("mod-btn-primary")),
		)
		.filter_map(|tag| html::attr(tag, "href"))
		.find(|link| is_file_link(link));
	let body = between(text, "full-text", "page__comments");
	Page {
		title: og_title(text).unwrap_or_default(),
		version: html::inner_after(text, "title=\"Version\" class=\"mod-chip\">", "</span>")
			.unwrap_or_default(),
		choices: choices(main, body),
	}
}

/// The download button, then every other file link in the description.
pub(super) fn choices(main: Option<String>, body: &str) -> Vec<Choice> {
	let mut out: Vec<Choice> = main
		.into_iter()
		.map(|link| Choice {
			key: MAIN.to_owned(),
			label: String::new(),
			link,
			main: true,
			section: String::new(),
			recommended: true,
			separate: false,
			games: None,
			version: String::new(),
			title: String::new(),
		})
		.collect();
	let anchors = anchors(body);
	let lines = boundaries(body);
	let mut sections = Sections::new(body, &lines, &anchors);
	for (ix, anchor) in anchors.iter().enumerate() {
		if !is_file_link(&anchor.href) {
			continue;
		}
		let label = label(body, &lines, &anchors, ix);
		if let Some(found) = out.iter_mut().find(|c| c.link == anchor.href) {
			// The button's link listed in the description tells which version it is.
			if found.label.is_empty() {
				found.games = game_range(&label);
				found.label = label;
			}
			continue;
		}
		let section = sections.at(anchor.start);
		let lower = format!("{section} {label}").to_lowercase();
		let separate =
			is_separate(&section.to_lowercase()) || is_separate_label(&label.to_lowercase());
		out.push(Choice {
			key: key_of(&label),
			recommended: LATEST.iter().any(|w| lower.contains(w)),
			separate,
			games: game_range(&label),
			version: String::new(),
			title: clean_title(&label),
			label,
			link: anchor.href.clone(),
			main: false,
			section,
		});
	}
	unique_keys(&mut out);
	out
}

/// Words that several links share, like "KMI" in a list of old versions, cannot tell them
/// apart after an update, so such a pick keeps to its exact link.
pub(super) fn unique_keys(choices: &mut [Choice]) {
	let keys: Vec<String> = choices.iter().map(|c| c.key.clone()).collect();
	for choice in choices.iter_mut().filter(|c| !c.main) {
		if choice.key.is_empty() || keys.iter().filter(|k| **k == choice.key).count() > 1 {
			choice.key = format!("link:{}", choice.link);
		}
	}
}

/// Words that mark a line as the newest file.
const LATEST: [&str; 6] = [
	"последн",
	"актуальн",
	"latest",
	"newest",
	"рекомендуем",
	"recommended",
];

/// A heading like "Translations" or "Mods for X"; one about versions is not.
fn is_separate(section: &str) -> bool {
	const VERSIONS: [&str; 2] = ["верси", "version"];
	const OWN: [&str; 12] = [
		"перевод",
		"translation",
		"русификатор",
		"моды",
		"mods",
		"объект",
		"object",
		"анимац",
		"animation",
		"addon",
		"аддон",
		"дополнительн",
	];
	!VERSIONS.iter().any(|w| section.contains(w)) && OWN.iter().any(|w| section.contains(w))
}

pub(super) fn is_separate_label(label: &str) -> bool {
	["перевод", "translation", "русификатор"]
		.iter()
		.any(|w| label.contains(w))
}

/// A library name from a line like "[Noir] Sex Toy (31.07.2019) - скачать".
fn clean_title(label: &str) -> String {
	let lower = label.to_lowercase();
	let cut = [
		" - скачать",
		" скачать",
		": скачать",
		" - download",
		" download",
	]
	.iter()
	.filter_map(|w| lower.find(w))
	.min()
	.unwrap_or(lower.len());
	// Lowercasing keeps byte offsets for these scripts, but stay safe on odd ones.
	let cut = if label.is_char_boundary(cut) {
		cut
	} else {
		label.len()
	};
	label[..cut]
		.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '[')
		.trim_end_matches(|c: char| c.is_whitespace() || ":-|".contains(c))
		.to_owned()
}

/// Game versions in a line: "[Для 1.123-1.128]", "for 1.52 - 1.59", or "1.128+".
pub(super) fn game_range(label: &str) -> Option<(u32, u32)> {
	// Game updates since 2018 are 1.40 and up; smaller numbers are mod versions.
	const OLDEST: u32 = 40;
	let bytes = label.as_bytes();
	let mut found: Vec<(usize, usize, u32)> = Vec::new();
	let mut i = 0;
	while i + 2 < bytes.len() {
		let starts = bytes[i] == b'1'
			&& bytes[i + 1] == b'.'
			&& bytes[i + 2].is_ascii_digit()
			&& (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'.'));
		if !starts {
			i += 1;
			continue;
		}
		let mut end = i + 2;
		while end < bytes.len() && bytes[end].is_ascii_digit() {
			end += 1;
		}
		let minor = label[i + 2..end].parse().unwrap_or(0);
		while end + 1 < bytes.len() && bytes[end] == b'.' && bytes[end + 1].is_ascii_digit() {
			end += 1;
			while end < bytes.len() && bytes[end].is_ascii_digit() {
				end += 1;
			}
		}
		found.push((i, end, minor));
		i = end;
	}
	for pair in found.windows(2) {
		let ((_, a_end, a), (b_start, _, b)) = (pair[0], pair[1]);
		let between = label[a_end..b_start].trim();
		if (between == "-" || between == "\u{2013}") && a >= OLDEST && b >= a {
			return Some((a, b));
		}
	}
	found
		.iter()
		.find(|(_, end, minor)| label[*end..].starts_with('+') && *minor >= OLDEST)
		.map(|&(_, _, minor)| (minor, u32::MAX))
}

/// Which heading is in force where: page headings, collapsed blocks, and short lines that end in ":".
struct Sections {
	events: Vec<(usize, Mark)>,
	next: usize,
	heading: String,
	blocks: Vec<String>,
	sub: String,
}

enum Mark {
	Heading(String),
	Open(String),
	Close,
	Sub(String),
}

impl Sections {
	fn new(body: &str, lines: &[usize], anchors: &[Anchor]) -> Self {
		let mut events = Vec::new();
		let mut from = 0;
		while let Some(found) = body[from..].find("<h") {
			let at = from + found;
			from = at + 2;
			let level = body.as_bytes().get(at + 2).copied().unwrap_or(0);
			if !(b'1'..=b'6').contains(&level) {
				continue;
			}
			let close = format!("</h{}", level as char);
			let Some(open_end) = body[at..].find('>').map(|e| at + e + 1) else {
				continue;
			};
			let Some(end) = body[open_end..].find(&close).map(|e| open_end + e) else {
				continue;
			};
			let text = trim_heading(&plain(&body[open_end..end]));
			if !text.is_empty() {
				events.push((at, Mark::Heading(text)));
			}
		}
		for (at, _) in body.match_indices("<!--dle_spoiler ") {
			let rest = &body[at + "<!--dle_spoiler ".len()..];
			let title = rest.find("-->").map_or("", |e| &rest[..e]);
			events.push((at, Mark::Open(trim_heading(&plain(title)))));
		}
		for (at, _) in body.match_indices("<!--/dle_spoiler") {
			events.push((at, Mark::Close));
		}
		for pair in lines.windows(2) {
			let (start, end) = (pair[0], pair[1]);
			let raw = &body[start..end];
			if raw.starts_with("<h")
				|| anchors
					.iter()
					.any(|a| a.start >= start && a.start < end && is_file_link(&a.href))
			{
				continue;
			}
			let text = plain(raw);
			if text.ends_with(':') && text.chars().count() <= 80 {
				events.push((start, Mark::Sub(trim_heading(&text))));
			}
		}
		events.sort_by_key(|(at, _)| *at);
		Self {
			events,
			next: 0,
			heading: String::new(),
			blocks: Vec::new(),
			sub: String::new(),
		}
	}

	/// The section at `at`; positions must come in order.
	fn at(&mut self, at: usize) -> String {
		while let Some((pos, mark)) = self.events.get(self.next) {
			if *pos > at {
				break;
			}
			match mark {
				Mark::Heading(text) => {
					self.heading = text.clone();
					self.blocks.clear();
					self.sub.clear();
				}
				Mark::Open(text) => {
					self.blocks.push(text.clone());
					self.sub.clear();
				}
				Mark::Close => {
					self.blocks.pop();
					self.sub.clear();
				}
				Mark::Sub(text) => self.sub = text.clone(),
			}
			self.next += 1;
		}
		let mut parts: Vec<&str> = Vec::new();
		parts.push(&self.heading);
		parts.extend(self.blocks.iter().map(String::as_str));
		parts.push(&self.sub);
		let parts: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
		parts.join(" / ")
	}
}

fn trim_heading(text: &str) -> String {
	text.trim().trim_end_matches(':').trim().to_owned()
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
	let from = text.find(start).unwrap_or(0);
	let to = text[from..].find(end).map_or(text.len(), |e| from + e);
	&text[from..to]
}

struct Anchor {
	/// Where `<a` starts and where `</a>` ends.
	start: usize,
	end: usize,
	href: String,
	text: String,
}

fn anchors(text: &str) -> Vec<Anchor> {
	let mut out = Vec::new();
	let mut from = 0;
	while let Some(found) = text[from..].find("<a ") {
		let start = from + found;
		let Some(open_end) = text[start..].find('>').map(|e| start + e + 1) else {
			break;
		};
		let (inner, end) = match text[open_end..].find("</a>") {
			Some(e) => (&text[open_end..open_end + e], open_end + e + 4),
			None => ("", open_end),
		};
		if let Some(href) = html::attr(&text[start..open_end], "href") {
			out.push(Anchor {
				start,
				end,
				href,
				text: plain(inner),
			});
		}
		from = end;
	}
	out
}

fn plain(fragment: &str) -> String {
	let mut out = String::with_capacity(fragment.len());
	let mut inside = false;
	for c in fragment.chars() {
		match c {
			'<' => {
				inside = true;
				out.push(' ');
			}
			'>' => inside = false,
			c if !inside => out.push(c),
			_ => {}
		}
	}
	html::decode_entities(&out)
		.split_whitespace()
		.collect::<Vec<_>>()
		.join(" ")
}

const BLOCKS: [&str; 14] = [
	"<p", "</p", "<br", "<li", "</li", "<div", "</div", "<h", "</h", "<tr", "</tr", "<td", "</td",
	"<hr",
];

/// Where lines start: every block tag, plus both ends of the text.
fn boundaries(body: &str) -> Vec<usize> {
	let mut cuts: Vec<usize> = BLOCKS
		.iter()
		.flat_map(|b| body.match_indices(b).map(|(i, _)| i))
		.chain([0, body.len()])
		.collect();
	cuts.sort_unstable();
	cuts.dedup();
	cuts
}

/// The line the link sits on, as a person reads it; the line above when the link is alone.
/// With several links on one line, each gets the line's start and its own stretch.
fn label(body: &str, lines: &[usize], anchors: &[Anchor], ix: usize) -> String {
	const LIMIT: usize = 120;
	let anchor = &anchors[ix];
	let line_start = lines
		.iter()
		.rev()
		.find(|&&c| c <= anchor.start)
		.copied()
		.unwrap_or(0);
	let line_end = lines
		.iter()
		.find(|&&c| c >= anchor.end)
		.copied()
		.unwrap_or(body.len());
	let on_line: Vec<&Anchor> = anchors
		.iter()
		.filter(|a| a.start >= line_start && a.end <= line_end)
		.collect();
	let own_text = |a: &Anchor| -> String {
		if a.text.starts_with("http") {
			String::new()
		} else {
			a.text.clone()
		}
	};
	let mut line = if on_line.len() > 1 {
		let first = on_line[0].start;
		let next = on_line
			.iter()
			.find(|a| a.start > anchor.start)
			.map_or(line_end, |a| a.start);
		format!(
			"{} {} {}",
			plain(&body[line_start..first]),
			own_text(anchor),
			plain(&body[anchor.end..next])
		)
	} else {
		format!(
			"{} {} {}",
			plain(&body[line_start..anchor.start]),
			own_text(anchor),
			plain(&body[anchor.end..line_end])
		)
	};
	line = line.split_whitespace().collect::<Vec<_>>().join(" ");
	if line.is_empty() {
		line = previous_line(&body[..line_start]);
	}
	let chars: Vec<char> = line.chars().collect();
	if chars.len() > LIMIT {
		line = chars[..LIMIT].iter().collect::<String>() + "...";
	}
	line
}

fn previous_line(before: &str) -> String {
	let mut end = before.len();
	for _ in 0..8 {
		let start = BLOCKS
			.iter()
			.filter_map(|b| before[..end].rfind(b))
			.max()
			.unwrap_or(0);
		let line = plain(&before[start..end]);
		if !line.is_empty() || start == 0 {
			return line;
		}
		end = start;
	}
	String::new()
}

/// Version numbers change with every upload, so they are left out of the key.
pub(super) fn key_of(label: &str) -> String {
	let words: Vec<String> = label
		.to_lowercase()
		.chars()
		.map(|c| if c.is_alphabetic() { c } else { ' ' })
		.collect::<String>()
		.split_whitespace()
		.map(str::to_owned)
		.collect();
	let start = words.len().saturating_sub(8);
	words[start..].join(" ")
}

/// Opening tags of every element that contains `marker`.
fn tags_with(text: &str, marker: &str) -> Vec<String> {
	let mut out = Vec::new();
	let mut from = 0;
	while let Some(found) = text[from..].find(marker) {
		let at = from + found;
		from = at + marker.len();
		if let Some(tag) = html::tag_with(&text[text[..at].rfind('<').unwrap_or(0)..], marker) {
			out.push(tag);
		}
	}
	out
}

/// The page title without the site's "section >> site name" tail.
fn og_title(text: &str) -> Option<String> {
	let tag = html::tag_with(text, "property=\"og:title\"")?;
	let title = html::attr(&tag, "content")?;
	let cut = [" \u{2014} ", " \u{bb} "]
		.iter()
		.filter_map(|sep| title.find(sep))
		.min()
		.unwrap_or(title.len());
	let title = title[..cut].trim().to_owned();
	(!title.is_empty()).then_some(title)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_synthira() {
		let text = r#"<meta property="og:title" content="Kiss &raquo; The Sims 4 &raquo; Synthira.ru">
			<h1 itemprop="name">Первый Поцелуй / First Kiss Mod</h1>
			<b itemprop="version">0.1</b>
			<div class="sxfs-content sxfs-article-body">
			<p>Перевод от Urayxor : <a href="https://t.me/c/1/114">Скачать</a> (Telegram)</p>
			<p>Публичная версия 1.8.0: <a href="https://modsfire.com/3D6I8lt2T6v7oyi">тут</a></p>
			<p>Patreon 2.0: <a href="https://modsfire.com/200uc4175p7D5T6">тут</a></p>
			</div>
			<section class="sxfs-download">
			<a href="https://modsfire.com/200uc4175p7D5T6" class="sxfs-download-btn" rel="nofollow">
			<a href="https://www.patreon.com/x/posts/y" class="sxfs-source-btn">"#;
		let page = synthira(text);
		assert_eq!(page.title, "Первый Поцелуй / First Kiss Mod");
		assert_eq!(page.version, "0.1");
		assert_eq!(page.choices.len(), 2);
		assert!(page.choices[0].main);
		assert_eq!(page.choices[0].link, "https://modsfire.com/200uc4175p7D5T6");
		assert_eq!(page.choices[0].label, "Patreon 2.0: тут");
		let other = &page.choices[1];
		assert_eq!(other.link, "https://modsfire.com/3D6I8lt2T6v7oyi");
		assert_eq!(other.label, "Публичная версия 1.8.0: тут");
		assert_eq!(other.key, "публичная версия тут");
	}

	#[test]
	fn reads_version_lists() {
		let body = r#"<div class="sxfs-article-body"><div><b>ПУБЛИЧНЫЕ ВЕРСИИ:</b><br><a href="https://modsfire.com/hH7v2C8cnymgaMK"><b>KMI 1.8.0</b></a><b>(31.03.2026) <span>(последняя публичная версия)</span></b><br><a href="https://modsfire.com/t4fjpoaDlB5MY2k"><b>KMI 1.7.1</b></a><b> </b><b>(01.11.2025) </b><br><a href="https://modsfire.com/x90m8c4o8ynHW3h"><b>KMI 1.7</b></a> (20.08.2025)</div>
			<div><b>ВЕРСИИ PATREON:</b></div><div><b><a href="https://modsfire.com/a8CjvhzWg2zrQk8">KMI 2.0</a> (29.11.2026) (последняя патреон версия)</b></div>
			<div><b><a href="https://modsfire.com/d36tI7cCHPiKoJQ">KMI 1.9.1</a> (27.07.2026)</b></div></div>
			<section class="sxfs-download"><a href="https://modsfire.com/hH7v2C8cnymgaMK" class="sxfs-download-btn">"#;
		let page = synthira(body);
		let shown: Vec<(&str, &str)> = page
			.choices
			.iter()
			.map(|c| (c.label.as_str(), c.key.as_str()))
			.collect();
		assert_eq!(
			shown,
			[
				("KMI 1.8.0 (31.03.2026) (последняя публичная версия)", MAIN),
				(
					"KMI 1.7.1 (01.11.2025)",
					"link:https://modsfire.com/t4fjpoaDlB5MY2k"
				),
				(
					"KMI 1.7 (20.08.2025)",
					"link:https://modsfire.com/x90m8c4o8ynHW3h"
				),
				(
					"KMI 2.0 (29.11.2026) (последняя патреон версия)",
					"kmi последняя патреон версия"
				),
				(
					"KMI 1.9.1 (27.07.2026)",
					"link:https://modsfire.com/d36tI7cCHPiKoJQ"
				),
			]
		);
	}

	#[test]
	fn groups_big_pages() {
		let body = r#"<div class="sxfs-article-body">
			<h2>Скачать WickedWhims</h2><div>ПУБЛИЧНЫЕ ВЕРСИИ:<br>[Для 1.120-1.123] Публичная версия WickedWhims v185h (13.02.2026) <a href="https://modsfire.com/aaaaaaaaaaaaaa1">скачать</a><br>[Для 1.121-1.128] Публичная версия WickedWhims v185k (23.05.2026) <a href="https://modsfire.com/aaaaaaaaaaaaaa2">скачать</a> (последняя публичная версия)</div>
			<!--dle_spoiler Прошлые версии мода --><div class="title_spoiler"><a href="javascript:ShowOrHide('x')">Прошлые версии мода</a></div><div>[Для 1.52 - 1.59] <a href="https://modsfire.com/aaaaaaaaaaaaaa3">WickedWhims 146.9 (18.10.2019)</a><!--spoiler_text_end--></div><!--/dle_spoiler-->
			<h2>Переводы \\ Translation WickedWhims</h2><table><tr><td><a href="/load/x.html">Русский перевод</a> &raquo; 185f</td></tr><tr><td><a href="https://modsfire.com/aaaaaaaaaaaaaa4">Polish Translation</a> &raquo; 167d</td><td> Автор: <a href="https://www.loverslab.com/x">Robi</a></td></tr></table>
			<div>Dumbaby's Nude Bottoms (19.11.2018) - <a href="https://modsfire.com/aaaaaaaaaaaaaa5">скачать</a> (for BOOTY) | <a href="https://modsfire.com/aaaaaaaaaaaaaa6">скачать</a> (without)</div>
			</div><section class="sxfs-download">"#;
		let page = synthira(body);
		type Row<'a> = (&'a str, &'a str, bool, bool, Option<(u32, u32)>);
		let rows: Vec<Row> = page
			.choices
			.iter()
			.map(|c| {
				(
					c.label.as_str(),
					c.section.as_str(),
					c.recommended,
					c.separate,
					c.games,
				)
			})
			.collect();
		assert_eq!(
			rows,
			[
				(
					"[Для 1.120-1.123] Публичная версия WickedWhims v185h (13.02.2026) скачать",
					"Скачать WickedWhims / ПУБЛИЧНЫЕ ВЕРСИИ",
					false,
					false,
					Some((120, 123))
				),
				(
					"[Для 1.121-1.128] Публичная версия WickedWhims v185k (23.05.2026) скачать (последняя публичная версия)",
					"Скачать WickedWhims / ПУБЛИЧНЫЕ ВЕРСИИ",
					true,
					false,
					Some((121, 128))
				),
				(
					"[Для 1.52 - 1.59] WickedWhims 146.9 (18.10.2019)",
					"Скачать WickedWhims / Прошлые версии мода",
					false,
					false,
					Some((52, 59))
				),
				(
					"Polish Translation \u{bb} 167d",
					"Переводы \\\\ Translation WickedWhims",
					false,
					true,
					None
				),
				(
					"Dumbaby's Nude Bottoms (19.11.2018) - скачать (for BOOTY) |",
					"Переводы \\\\ Translation WickedWhims",
					false,
					true,
					None
				),
				(
					"Dumbaby's Nude Bottoms (19.11.2018) - скачать (without)",
					"Переводы \\\\ Translation WickedWhims",
					false,
					true,
					None
				),
			]
		);
		assert_eq!(page.choices[3].title, "Polish Translation \u{bb} 167d");
		assert_eq!(page.choices[4].title, "Dumbaby's Nude Bottoms (19.11.2018)");
		assert_eq!(game_range("for 1.128+"), Some((128, u32::MAX)));
		assert_eq!(game_range("KMI 1.5 (14.12.2024)"), None);
	}

	#[test]
	fn keys_survive_new_versions() {
		assert_eq!(key_of("Download v1.551:"), key_of("Download v1.625:"));
	}

	#[test]
	fn reads_aqxaromods() {
		let text = "<meta property=\"og:title\" content=\"Sims 4 Viewer v1.625 \u{2014} The Sims 4 / Programs \u{bb} AqxaroMods.com\">
			<span title=\"Version\" class=\"mod-chip\"><i class=\"fa\"></i> <b>1.625</b></span>
			<a class=\"mod-btn mod-btn-primary fsx-action\" href=\"https://boosty.to/a/posts/b\" title=\"Download\">
			<a class=\"mod-btn mod-btn-ghost fsx-action\" href=\"https://www.patreon.com/x\" title=\"Mirror\">
			<a class=\"mod-btn mod-btn-ghost fsx-action\" href=\"https://modsfire.com/UPPow74GLvikdC2\" title=\"Mirror\">
			<a href=\"https://modsfire.com/?rf=6192\">ref</a>
			<div class=\"full-text\"><p>Download v1.551: <a href=\"https://modsfire.com/MD46tgQ0K1a6980\">https://modsfire.com/MD46tgQ0K1a6980</a></p></div>
			<div class=\"page__comments\"><a href=\"https://mega.nz/file/x#y\">comment</a></div>";
		let page = aqxaromods(text);
		assert_eq!(page.title, "Sims 4 Viewer v1.625");
		assert_eq!(page.version, "1.625");
		let links: Vec<&str> = page.choices.iter().map(|c| c.link.as_str()).collect();
		assert_eq!(
			links,
			[
				"https://modsfire.com/UPPow74GLvikdC2",
				"https://modsfire.com/MD46tgQ0K1a6980"
			]
		);
		assert_eq!(page.choices[1].label, "Download v1.551:");
	}
}
