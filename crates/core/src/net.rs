//! The HTTP client every download goes through.

use std::future::Future;
use std::path::{Path, PathBuf};

use rust_i18n::t;

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("{}", t!("net.network", error = .0))]
	Network(String),
	#[error("{}", t!("net.write_failed", path = .0.display()))]
	WriteFailed(PathBuf),
	#[error("{}", t!("net.cancelled"))]
	Cancelled,
	#[error("{}", t!("net.status", code = .0))]
	Status(u16),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Clone)]
pub struct Client {
	http: reqwest::Client,
	/// The person's Nexus Mods API key; empty when they gave none.
	nexus_key: String,
}

impl Client {
	pub fn new() -> Result<Self> {
		let http = reqwest::Client::builder()
			.user_agent(concat!("sims4-mod-manager/", env!("CARGO_PKG_VERSION")))
			.build()
			.map_err(|e| Error::Network(e.to_string()))?;
		Ok(Self {
			http,
			nexus_key: String::new(),
		})
	}

	/// Keeps cookies between requests, for hosts that tie a download to an earlier page visit.
	/// `preset` holds `(site, "name=value")` pairs to send from the start, such as a sign-in.
	pub fn with_cookies(preset: &[(&str, String)]) -> Result<Self> {
		let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
		for (site, cookie) in preset {
			if let Ok(url) = reqwest::Url::parse(site) {
				let domain = url
					.host_str()
					.unwrap_or_default()
					.trim_start_matches("www.");
				jar.add_cookie_str(&format!("{cookie}; Domain={domain}; Path=/"), &url);
			}
		}
		let http = reqwest::Client::builder()
			.user_agent(concat!("sims4-mod-manager/", env!("CARGO_PKG_VERSION")))
			.cookie_provider(jar)
			.build()
			.map_err(|e| Error::Network(e.to_string()))?;
		Ok(Self {
			http,
			nexus_key: String::new(),
		})
	}

	pub fn with_nexus_key(mut self, key: &str) -> Self {
		key.trim().clone_into(&mut self.nexus_key);
		self
	}

	pub fn nexus_key(&self) -> &str {
		&self.nexus_key
	}

	/// `None` on 404.
	pub async fn fetch_optional(&self, url: &str) -> std::result::Result<Option<Vec<u8>>, String> {
		let response = self.http.get(url).send().await.map_err(|e| e.to_string())?;
		if response.status() == reqwest::StatusCode::NOT_FOUND {
			return Ok(None);
		}
		let response = response.error_for_status().map_err(|e| e.to_string())?;
		let bytes = response.bytes().await.map_err(|e| e.to_string())?;
		Ok(Some(bytes.to_vec()))
	}

	/// Small downloads kept in memory, such as preview images.
	pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>> {
		self.send(self.http.get(url)).await
	}

	/// A GET with extra headers, such as an API key.
	pub async fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>> {
		let mut request = self.http.get(url);
		for (name, value) in headers {
			request = request.header(*name, *value);
		}
		self.send(request).await
	}

	/// The page at `url`, or `None` when the answer is a file; the file is not downloaded.
	pub async fn page_or_file(
		&self,
		url: &str,
		headers: &[(&str, &str)],
	) -> Result<Option<String>> {
		let mut request = self.http.get(url);
		for (name, value) in headers {
			request = request.header(*name, *value);
		}
		let response = request
			.send()
			.await
			.map_err(|e| Error::Network(e.to_string()))?;
		let status = response.status();
		if !status.is_success() {
			return Err(Error::Status(status.as_u16()));
		}
		let html = response
			.headers()
			.get(reqwest::header::CONTENT_TYPE)
			.and_then(|v| v.to_str().ok())
			.is_some_and(|v| v.trim_start().starts_with("text/html"));
		if !html {
			return Ok(None);
		}
		let text = response
			.text()
			.await
			.map_err(|e| Error::Network(e.to_string()))?;
		Ok(Some(text))
	}

	/// A POST of a JSON body with extra headers.
	pub async fn post_json(
		&self,
		url: &str,
		body: &serde_json::Value,
		headers: &[(&str, &str)],
	) -> Result<Vec<u8>> {
		let mut request = self
			.http
			.post(url)
			.header("Content-Type", "application/json")
			.body(body.to_string());
		for (name, value) in headers {
			request = request.header(*name, *value);
		}
		self.send(request).await
	}

	async fn send(&self, request: reqwest::RequestBuilder) -> Result<Vec<u8>> {
		let response = request
			.send()
			.await
			.map_err(|e| Error::Network(e.to_string()))?;
		let status = response.status();
		if !status.is_success() {
			return Err(Error::Status(status.as_u16()));
		}
		let bytes = response
			.bytes()
			.await
			.map_err(|e| Error::Network(e.to_string()))?;
		Ok(bytes.to_vec())
	}

	/// Through a temp file; `on_progress(received, total)` runs after each chunk.
	pub async fn download(
		&self,
		url: &str,
		file: &Path,
		on_progress: impl FnMut(u64, Option<u64>),
		cancel: impl Future<Output = ()>,
	) -> Result<()> {
		self.download_to(
			url,
			&[],
			|_| file.to_path_buf(),
			|_| {},
			on_progress,
			cancel,
		)
		.await
		.map(|_| ())
	}

	/// Like [`Self::download`], with the file picked once the server has named it, and every
	/// chunk passed through `transform` before it is written.
	pub async fn download_to(
		&self,
		url: &str,
		headers: &[(&str, &str)],
		target: impl FnOnce(&Fetched) -> PathBuf,
		mut transform: impl FnMut(&mut [u8]),
		mut on_progress: impl FnMut(u64, Option<u64>),
		cancel: impl Future<Output = ()>,
	) -> Result<(PathBuf, Fetched)> {
		use std::io::Write;

		let partial: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::default();
		let remember = |path: &Path| {
			*partial
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner) = Some(path.to_path_buf());
		};
		let work = async {
			let mut request = self.http.get(url);
			for (name, value) in headers {
				request = request.header(*name, *value);
			}
			let mut response = request
				.send()
				.await
				.map_err(|e| Error::Network(e.to_string()))?;
			let status = response.status();
			if !status.is_success() {
				return Err(Error::Status(status.as_u16()));
			}
			let fetched = Fetched::from_response(&response);
			let file = target(&fetched);
			if let Some(parent) = file.parent() {
				std::fs::create_dir_all(parent).map_err(|_| Error::WriteFailed(file.clone()))?;
			}
			let mut temp = file.clone().into_os_string();
			temp.push(".partial");
			let temp = PathBuf::from(temp);
			remember(&temp);
			let total = response.content_length();
			let mut out =
				std::fs::File::create(&temp).map_err(|_| Error::WriteFailed(temp.clone()))?;
			let mut received = 0;
			while let Some(chunk) = response
				.chunk()
				.await
				.map_err(|e| Error::Network(e.to_string()))?
			{
				let mut data = chunk.to_vec();
				transform(&mut data);
				out.write_all(&data)
					.map_err(|_| Error::WriteFailed(temp.clone()))?;
				received += data.len() as u64;
				on_progress(received, total);
			}
			out.flush().map_err(|_| Error::WriteFailed(temp.clone()))?;
			drop(out);
			std::fs::rename(&temp, &file).map_err(|_| Error::WriteFailed(file.clone()))?;
			Ok((file, fetched))
		};
		let outcome = tokio::select! {
			outcome = work => outcome,
			() = cancel => Err(Error::Cancelled),
		};
		if outcome.is_err()
			&& let Some(temp) = partial
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner)
				.take()
		{
			let _ = std::fs::remove_file(temp);
		}
		outcome
	}
}

/// What the server said about a download before sending it.
#[derive(Debug, Clone)]
pub struct Fetched {
	/// From Content-Disposition, else the last part of the address.
	pub name: String,
	/// A web page came instead of a file, such as a login or error page.
	pub html: bool,
}

impl Fetched {
	fn from_response(response: &reqwest::Response) -> Self {
		let headers = response.headers();
		let html = headers
			.get(reqwest::header::CONTENT_TYPE)
			.and_then(|v| v.to_str().ok())
			.is_some_and(|v| v.trim_start().starts_with("text/html"));
		let name = headers
			.get(reqwest::header::CONTENT_DISPOSITION)
			.and_then(|v| disposition_name(v.as_bytes()))
			.or_else(|| {
				response
					.url()
					.path_segments()?
					.rev()
					.find(|s| !s.is_empty())
					.map(crate::links::percent_decode)
			})
			.unwrap_or_else(|| "download".to_owned());
		Self { name, html }
	}
}

/// `filename*=UTF-8''...` wins over `filename="..."`.
fn disposition_name(header: &[u8]) -> Option<String> {
	let text = String::from_utf8_lossy(header);
	let mut plain = None;
	for part in text.split(';') {
		let Some((key, value)) = part.split_once('=') else {
			continue;
		};
		let value = value.trim();
		match key.trim().to_ascii_lowercase().as_str() {
			"filename*" => {
				let encoded = value.rsplit('\'').next().unwrap_or(value);
				let name = crate::links::percent_decode(encoded.trim_matches('"'));
				if !name.is_empty() {
					return Some(name);
				}
			}
			"filename" => plain = Some(value.trim_matches('"').to_owned()),
			_ => {}
		}
	}
	plain.filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_from_disposition() {
		assert_eq!(
			disposition_name(b"attachment; filename=\"CROSS Walls (Part2).rar\"").unwrap(),
			"CROSS Walls (Part2).rar"
		);
		assert_eq!(
			disposition_name(
				b"attachment; filename=\"a.zip\"; filename*=UTF-8''%D0%9C%D0%BE%D0%B4.zip"
			)
			.unwrap(),
			"\u{41c}\u{43e}\u{434}.zip"
		);
		assert_eq!(disposition_name(b"inline"), None);
	}
}
