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

pub struct Client {
	http: reqwest::Client,
}

impl Client {
	pub fn new() -> Result<Self> {
		let http = reqwest::Client::builder()
			.user_agent(concat!("sims4-mod-manager/", env!("CARGO_PKG_VERSION")))
			.build()
			.map_err(|e| Error::Network(e.to_string()))?;
		Ok(Self { http })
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
		mut on_progress: impl FnMut(u64, Option<u64>),
		cancel: impl Future<Output = ()>,
	) -> Result<()> {
		use std::io::Write;

		let partial = file.with_extension("partial");
		let result = async {
			let mut response = self
				.http
				.get(url)
				.send()
				.await
				.and_then(reqwest::Response::error_for_status)
				.map_err(|e| Error::Network(e.to_string()))?;
			let total = response.content_length();
			let mut out =
				std::fs::File::create(&partial).map_err(|_| Error::WriteFailed(partial.clone()))?;
			let mut received = 0;
			while let Some(chunk) = response
				.chunk()
				.await
				.map_err(|e| Error::Network(e.to_string()))?
			{
				out.write_all(&chunk)
					.map_err(|_| Error::WriteFailed(partial.clone()))?;
				received += chunk.len() as u64;
				on_progress(received, total);
			}
			out.flush()
				.map_err(|_| Error::WriteFailed(partial.clone()))?;
			Ok::<(), Error>(())
		};
		let outcome = tokio::select! {
			outcome = result => outcome,
			() = cancel => Err(Error::Cancelled),
		};
		match outcome {
			Ok(()) => {
				std::fs::rename(&partial, file).map_err(|_| Error::WriteFailed(file.to_path_buf()))
			}
			Err(e) => {
				let _ = std::fs::remove_file(&partial);
				Err(e)
			}
		}
	}
}
