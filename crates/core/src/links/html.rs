//! HTML reading for download pages. Hosts change their markup often, so parsing is lenient.

/// The text between `start` and the next `end`, tags removed and entities decoded.
pub fn inner_after(html: &str, start: &str, end: &str) -> Option<String> {
	let from = html.find(start)? + start.len();
	let rest = &html[from..];
	// `start` may be an unfinished tag such as "<h3".
	let rest = if start.starts_with('<') && !start.ends_with('>') {
		&rest[rest.find('>')? + 1..]
	} else {
		rest
	};
	let text = &rest[..rest.find(end)?];
	let text = strip_tags(text);
	let text = decode_entities(text.trim());
	(!text.is_empty()).then_some(text)
}

fn strip_tags(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut inside = false;
	for c in text.chars() {
		match c {
			'<' => inside = true,
			'>' => inside = false,
			c if !inside => out.push(c),
			_ => {}
		}
	}
	out
}

/// The whole opening tag that contains `marker`.
pub fn tag_with(html: &str, marker: &str) -> Option<String> {
	let at = html.find(marker)?;
	let start = html[..at].rfind('<')?;
	let end = at + html[at..].find('>')?;
	Some(html[start..=end].to_owned())
}

pub fn attr(tag: &str, name: &str) -> Option<String> {
	let mut search = 0;
	while let Some(found) = tag[search..].find(name) {
		let at = search + found;
		search = at + name.len();
		let before_ok = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
		let rest = tag[search..].trim_start();
		if !before_ok || !rest.starts_with('=') {
			continue;
		}
		let rest = rest[1..].trim_start();
		let quote = rest.chars().next()?;
		let value = if quote == '"' || quote == '\'' {
			let rest = &rest[1..];
			&rest[..rest.find(quote)?]
		} else {
			let end = rest
				.find(|c: char| c.is_ascii_whitespace() || c == '>')
				.unwrap_or(rest.len());
			&rest[..end]
		};
		return Some(decode_entities(value));
	}
	None
}

/// `(href, text)` of every link.
pub fn links(html: &str) -> Vec<(String, String)> {
	let mut out = Vec::new();
	let mut rest = html;
	while let Some(start) = rest.find("<a ") {
		rest = &rest[start..];
		let Some(tag_end) = rest.find('>') else { break };
		let tag = &rest[..=tag_end];
		let body = &rest[tag_end + 1..];
		let text = body.find("</a>").map_or("", |end| &body[..end]);
		if let Some(href) = attr(tag, "href") {
			out.push((href, decode_entities(strip_tags(text).trim())));
		}
		rest = body;
	}
	out
}

/// Where a GET form with this id leads, its hidden fields in the query.
pub fn form(html: &str, id: &str) -> Option<String> {
	let tag = tag_with(html, &format!("id=\"{id}\""))?;
	let action = attr(&tag, "action")?;
	let start = html.find(&tag)? + tag.len();
	let body = &html[start..];
	let body = &body[..body.find("</form>").unwrap_or(body.len())];
	let mut url = reqwest::Url::parse(&action).ok()?;
	{
		let mut pairs = url.query_pairs_mut();
		let mut rest = body;
		while let Some(at) = rest.find("<input") {
			rest = &rest[at..];
			let end = rest.find('>').unwrap_or(rest.len() - 1);
			let input = &rest[..=end];
			if attr(input, "type").as_deref() == Some("hidden")
				&& let Some(name) = attr(input, "name")
			{
				pairs.append_pair(&name, &attr(input, "value").unwrap_or_default());
			}
			rest = &rest[end + 1..];
		}
	}
	Some(url.to_string())
}

pub fn decode_entities(text: &str) -> String {
	if !text.contains('&') {
		return text.to_owned();
	}
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some(at) = rest.find('&') {
		out.push_str(&rest[..at]);
		rest = &rest[at..];
		let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
			out.push('&');
			rest = &rest[1..];
			continue;
		};
		let entity = &rest[1..end];
		let decoded = match entity {
			"amp" => Some('&'),
			"lt" => Some('<'),
			"gt" => Some('>'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			"nbsp" => Some(' '),
			"laquo" => Some('\u{ab}'),
			"raquo" => Some('\u{bb}'),
			"ndash" => Some('\u{2013}'),
			"mdash" => Some('\u{2014}'),
			"hellip" => Some('\u{2026}'),
			"lsquo" => Some('\u{2018}'),
			"rsquo" => Some('\u{2019}'),
			"ldquo" => Some('\u{201c}'),
			"rdquo" => Some('\u{201d}'),
			"bull" => Some('\u{2022}'),
			"middot" => Some('\u{b7}'),
			"times" => Some('\u{d7}'),
			"copy" => Some('\u{a9}'),
			"reg" => Some('\u{ae}'),
			"trade" => Some('\u{2122}'),
			_ => entity
				.strip_prefix("#x")
				.or_else(|| entity.strip_prefix("#X"))
				.and_then(|hex| u32::from_str_radix(hex, 16).ok())
				.or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
				.and_then(char::from_u32),
		};
		match decoded {
			Some(c) => {
				out.push(c);
				rest = &rest[end + 1..];
			}
			None => {
				out.push('&');
				rest = &rest[1..];
			}
		}
	}
	out.push_str(rest);
	out
}

pub fn percent_decode(text: &str) -> String {
	let bytes = text.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		let hex = bytes
			.get(i + 1..i + 3)
			.and_then(|h| std::str::from_utf8(h).ok())
			.and_then(|h| u8::from_str_radix(h, 16).ok());
		match (bytes[i], hex) {
			(b'%', Some(b)) => {
				out.push(b);
				i += 3;
			}
			(b, _) => {
				out.push(b);
				i += 1;
			}
		}
	}
	String::from_utf8_lossy(&out).into_owned()
}

pub fn percent_encode(text: &str) -> String {
	text.bytes()
		.map(|b| {
			if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
				(b as char).to_string()
			} else {
				format!("%{b:02X}")
			}
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_pages() {
		let html = r#"<h3 class="x">Walls &amp; Floors.rar (3 MB)</h3>
			<a class="btn" id="downloadButton" href="https://d.example/f?a=1&amp;b=2">Download</a>
			<a href="/download/5/">[VxS] Tank.package</a>"#;
		assert_eq!(
			inner_after(html, "<h3", "</h3>").unwrap(),
			"Walls & Floors.rar (3 MB)"
		);
		let tag = tag_with(html, "id=\"downloadButton\"").unwrap();
		assert_eq!(attr(&tag, "href").unwrap(), "https://d.example/f?a=1&b=2");
		assert_eq!(attr(&tag, "id").unwrap(), "downloadButton");
		let links = links(html);
		assert_eq!(
			links[1],
			("/download/5/".into(), "[VxS] Tank.package".into())
		);
	}

	#[test]
	fn follows_forms() {
		let html = r#"<form id="download-form" action="https://drive.usercontent.google.com/download" method="get">
			<input type="submit" value="Download anyway"/>
			<input type="hidden" name="id" value="ID1"><input type="hidden" name="confirm" value="t">
			<input type="hidden" name="uuid" value="u-1"></form>"#;
		assert_eq!(
			form(html, "download-form").unwrap(),
			"https://drive.usercontent.google.com/download?id=ID1&confirm=t&uuid=u-1"
		);
	}

	#[test]
	fn percent() {
		assert_eq!(percent_decode("Mod%20One%D0%AF.zip"), "Mod OneЯ.zip");
		assert_eq!(
			decode_entities("a &raquo; b &mdash; c"),
			"a \u{bb} b \u{2014} c"
		);
		assert_eq!(
			percent_encode("https://disk.yandex.ru/d/a b"),
			"https%3A%2F%2Fdisk.yandex.ru%2Fd%2Fa%20b"
		);
	}
}
