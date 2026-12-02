//! Takes one site cookie from the person's browser, after they agree to it.
//!
//! Firefox and its forks keep cookies in plain SQLite. Chromium-based browsers encrypt them
//! with a password kept in KWallet or the Secret Service, so those are tried only after Firefox.

use std::path::{Path, PathBuf};

use aes::Aes128;
use aes::cipher::{Array, BlockCipherDecrypt, KeyInit};
use rust_i18n::t;

/// The cookie and where it came from, to tell the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
	pub browser: String,
	pub profile: String,
	pub value: String,
}

struct Candidate {
	found: Found,
	/// Seconds since the Unix epoch; the most recent wins.
	last_used: i64,
	profile: PathBuf,
	/// Index in [`CHROMIUMS`]; `None` for Firefox and its forks.
	chromium: Option<usize>,
}

/// Looks for the cookie `name` of `domain` (like "patreon.com") in every known browser.
pub fn find(domain: &str, name: &str) -> Result<Found, String> {
	find_many(domain, name, &[]).map(|(found, _)| found)
}

/// Like [`find`], plus the cookies `extra` from the same browser profile as `(name, value)`;
/// a site may spread its sign-in over several cookies. Missing extras are left out.
pub fn find_many(
	domain: &str,
	name: &str,
	extra: &[&str],
) -> Result<(Found, Vec<(String, String)>), String> {
	let home = directories::BaseDirs::new()
		.map(|d| d.home_dir().to_path_buf())
		.ok_or_else(|| t!("err.no_platform_dirs").into_owned())?;
	let mut errors = Vec::new();
	let mut found: Vec<Candidate> = Vec::new();
	for (browser, root) in firefox_roots(&home) {
		for profile in firefox_profiles(&root) {
			match firefox_cookie(&profile, domain, name) {
				Ok(Some((value, last_used))) => found.push(Candidate {
					found: Found {
						browser: browser.to_owned(),
						profile: profile_name(&profile),
						value,
					},
					last_used,
					profile,
					chromium: None,
				}),
				Ok(None) => {}
				Err(e) => errors.push(format!("{browser}: {e}")),
			}
		}
	}
	if found.is_empty() {
		for (ix, chromium) in CHROMIUMS.iter().enumerate() {
			for root in chromium.roots(&home) {
				for profile in chromium_profiles(&root) {
					match chromium_cookie(chromium, &profile, domain, name) {
						Ok(Some((value, last_used))) => found.push(Candidate {
							found: Found {
								browser: chromium.name.to_owned(),
								profile: profile_name(&profile),
								value,
							},
							last_used,
							profile,
							chromium: Some(ix),
						}),
						Ok(None) => {}
						Err(e) => errors.push(format!("{}: {e}", chromium.name)),
					}
				}
			}
		}
	}
	match found.into_iter().max_by_key(|c| c.last_used) {
		Some(candidate) => {
			let others = extra
				.iter()
				.filter_map(|other| {
					let value = match candidate.chromium {
						None => firefox_cookie(&candidate.profile, domain, other),
						Some(ix) => {
							chromium_cookie(&CHROMIUMS[ix], &candidate.profile, domain, other)
						}
					};
					Some(((*other).to_owned(), value.ok()??.0))
				})
				.collect();
			Ok((candidate.found, others))
		}
		None if errors.is_empty() => Err(t!("cookie.not_found", domain = domain).into_owned()),
		None => Err(t!(
			"cookie.not_found_errors",
			domain = domain,
			errors = errors.join("; ")
		)
		.into_owned()),
	}
}

fn profile_name(profile: &Path) -> String {
	profile
		.file_name()
		.map(|n| n.to_string_lossy().into_owned())
		.unwrap_or_default()
}

/// A copy of the database, since the running browser keeps the original locked.
fn open_copy(db: &Path) -> Result<(tempfile::TempDir, rusqlite::Connection), String> {
	let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
	let name = db.file_name().unwrap_or_default();
	let copy = dir.path().join(name);
	std::fs::copy(db, &copy).map_err(|e| e.to_string())?;
	// Recent changes sit in the write-ahead log until the browser merges them.
	for suffix in ["-wal", "-shm"] {
		let mut side = db.as_os_str().to_owned();
		side.push(suffix);
		let mut target = copy.as_os_str().to_owned();
		target.push(suffix);
		let _ = std::fs::copy(PathBuf::from(side), PathBuf::from(target));
	}
	let connection = rusqlite::Connection::open(&copy).map_err(|e| e.to_string())?;
	Ok((dir, connection))
}

fn host_matches(host: &str, domain: &str) -> bool {
	let host = host.trim_start_matches('.');
	host == domain || host.ends_with(&format!(".{domain}"))
}

// Firefox

fn firefox_roots(home: &Path) -> Vec<(&'static str, PathBuf)> {
	[
		("Firefox", ".config/mozilla/firefox"),
		("Firefox", ".mozilla/firefox"),
		(
			"Firefox",
			".var/app/org.mozilla.firefox/config/mozilla/firefox",
		),
		("Firefox", ".var/app/org.mozilla.firefox/.mozilla/firefox"),
		("Firefox", "snap/firefox/common/.mozilla/firefox"),
		("LibreWolf", ".librewolf"),
		("LibreWolf", ".config/librewolf/librewolf"),
		(
			"LibreWolf",
			".var/app/io.gitlab.librewolf-community/.librewolf",
		),
		("Zen", ".zen"),
		("Zen", ".var/app/app.zen_browser.zen/.zen"),
		("Floorp", ".floorp"),
		("Waterfox", ".waterfox"),
	]
	.into_iter()
	.map(|(name, dir)| (name, home.join(dir)))
	.filter(|(_, dir)| dir.join("profiles.ini").is_file())
	.collect()
}

/// Profiles from profiles.ini, the one in use first; leftover backup folders are not profiles.
fn firefox_profiles(root: &Path) -> Vec<PathBuf> {
	let Ok(text) = std::fs::read_to_string(root.join("profiles.ini")) else {
		return Vec::new();
	};
	let mut preferred = Vec::new();
	let mut others = Vec::new();
	let mut section = String::new();
	let (mut path, mut relative, mut default) = (None::<String>, true, false);
	let mut flush = |section: &str, path: &mut Option<String>, relative: bool, default: bool| {
		if let Some(p) = path.take() {
			let dir = if relative {
				root.join(&p)
			} else {
				PathBuf::from(&p)
			};
			if section.starts_with("Install") || default {
				preferred.push(dir);
			} else {
				others.push(dir);
			}
		}
	};
	for line in text.lines().map(str::trim) {
		if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
			flush(&section, &mut path, relative, default);
			section = name.to_owned();
			(relative, default) = (true, false);
			continue;
		}
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		match (key, section.starts_with("Install")) {
			// An install section names its profile by relative path under "Default".
			("Default", true) => path = Some(value.to_owned()),
			("Default", false) => default = value == "1",
			("Path", false) => path = Some(value.to_owned()),
			("IsRelative", false) => relative = value == "1",
			_ => {}
		}
	}
	flush(&section, &mut path, relative, default);
	let mut out: Vec<PathBuf> = Vec::new();
	for dir in preferred.into_iter().chain(others) {
		if !out.contains(&dir) && dir.join("cookies.sqlite").is_file() {
			out.push(dir);
		}
	}
	out
}

fn firefox_cookie(
	profile: &Path,
	domain: &str,
	name: &str,
) -> Result<Option<(String, i64)>, String> {
	let (_dir, db) = open_copy(&profile.join("cookies.sqlite"))?;
	let mut query = db
		.prepare("SELECT host, value, lastAccessed FROM moz_cookies WHERE name = ?1")
		.map_err(|e| e.to_string())?;
	let rows = query
		.query_map([name], |row| {
			Ok((
				row.get::<_, String>(0)?,
				row.get::<_, String>(1)?,
				row.get::<_, i64>(2)?,
			))
		})
		.map_err(|e| e.to_string())?;
	let mut best: Option<(String, i64)> = None;
	for (host, value, accessed) in rows.flatten() {
		// Firefox counts microseconds.
		let used = accessed / 1_000_000;
		if host_matches(&host, domain)
			&& !value.is_empty()
			&& best.as_ref().is_none_or(|b| used > b.1)
		{
			best = Some((value, used));
		}
	}
	Ok(best)
}

// Chromium

struct Chromium {
	name: &'static str,
	dirs: &'static [&'static str],
	/// The keyring entry holding the cookie password, and the KWallet folder it is in.
	storage: &'static str,
	wallet_folder: &'static str,
	/// The Secret Service "application" attribute.
	application: &'static str,
}

impl Chromium {
	fn roots(&self, home: &Path) -> Vec<PathBuf> {
		self.dirs
			.iter()
			.map(|d| home.join(d))
			.filter(|d| d.is_dir())
			.collect()
	}
}

const CHROMIUMS: [Chromium; 5] = [
	Chromium {
		name: "Google Chrome",
		dirs: &[
			".config/google-chrome",
			".var/app/com.google.Chrome/config/google-chrome",
		],
		storage: "Chrome Safe Storage",
		wallet_folder: "Chrome Keys",
		application: "chrome",
	},
	Chromium {
		name: "Chromium",
		dirs: &[
			".config/chromium",
			".var/app/org.chromium.Chromium/config/chromium",
		],
		storage: "Chromium Safe Storage",
		wallet_folder: "Chromium Keys",
		application: "chromium",
	},
	Chromium {
		name: "Brave",
		dirs: &[
			".config/BraveSoftware/Brave-Browser",
			".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser",
		],
		storage: "Brave Safe Storage",
		wallet_folder: "Brave Keys",
		application: "brave",
	},
	Chromium {
		name: "Microsoft Edge",
		dirs: &[
			".config/microsoft-edge",
			".var/app/com.microsoft.Edge/config/microsoft-edge",
		],
		storage: "Microsoft Edge Safe Storage",
		wallet_folder: "Microsoft Edge Keys",
		application: "microsoft-edge",
	},
	Chromium {
		name: "Vivaldi",
		dirs: &[".config/vivaldi"],
		storage: "Vivaldi Safe Storage",
		wallet_folder: "Vivaldi Keys",
		application: "vivaldi",
	},
];

/// "Default" and "Profile N" folders that have a cookie database.
fn chromium_profiles(root: &Path) -> Vec<PathBuf> {
	let Ok(read) = std::fs::read_dir(root) else {
		return Vec::new();
	};
	let mut out: Vec<PathBuf> = read
		.flatten()
		.map(|e| e.path())
		.filter(|p| {
			let name = profile_name(p);
			(name == "Default" || name.starts_with("Profile ")) && chromium_db(p).is_some()
		})
		.collect();
	out.sort();
	out
}

fn chromium_db(profile: &Path) -> Option<PathBuf> {
	[profile.join("Network/Cookies"), profile.join("Cookies")]
		.into_iter()
		.find(|p| p.is_file())
}

fn chromium_cookie(
	browser: &Chromium,
	profile: &Path,
	domain: &str,
	name: &str,
) -> Result<Option<(String, i64)>, String> {
	let Some(path) = chromium_db(profile) else {
		return Ok(None);
	};
	let (_dir, db) = open_copy(&path)?;
	let version: i64 = db
		.query_row("SELECT value FROM meta WHERE key = 'version'", [], |row| {
			row.get::<_, String>(0)
		})
		.ok()
		.and_then(|v| v.parse().ok())
		.unwrap_or(0);
	let mut query = db
		.prepare(
			"SELECT host_key, value, encrypted_value, last_access_utc FROM cookies WHERE name = ?1",
		)
		.map_err(|e| e.to_string())?;
	let rows: Vec<(String, String, Vec<u8>, i64)> = query
		.query_map([name], |row| {
			Ok((
				row.get::<_, String>(0)?,
				row.get::<_, String>(1)?,
				row.get::<_, Vec<u8>>(2)?,
				row.get::<_, i64>(3)?,
			))
		})
		.map_err(|e| e.to_string())?
		.flatten()
		.filter(|(host, ..)| host_matches(host, domain))
		.collect();
	let Some((_, plain, encrypted, accessed)) = rows.into_iter().max_by_key(|r| r.3) else {
		return Ok(None);
	};
	// Chromium counts microseconds since 1601.
	let used = accessed / 1_000_000 - 11_644_473_600;
	if !plain.is_empty() {
		return Ok(Some((plain, used)));
	}
	let value = decrypt(browser, &encrypted, version)?;
	Ok(Some((value, used)))
}

/// "v10" uses a fixed password; "v11" one from the keyring.
fn decrypt(browser: &Chromium, data: &[u8], version: i64) -> Result<String, String> {
	let (prefix, body) = data.split_at(3.min(data.len()));
	let passwords: Vec<Vec<u8>> = match prefix {
		b"v10" => vec![b"peanuts".to_vec()],
		b"v11" => {
			let mut list: Vec<Vec<u8>> = keyring_password(browser).into_iter().collect();
			// Without a keyring Chromium falls back to an empty password.
			list.push(Vec::new());
			list
		}
		_ => return Err(t!("cookie.unknown_format").into_owned()),
	};
	for password in passwords {
		if let Some(plain) = cbc_decrypt(&derive_key(&password), body) {
			// Since database version 24 the value starts with a hash of the host.
			let plain = if version >= 24 && plain.len() >= 32 {
				&plain[32..]
			} else {
				&plain[..]
			};
			if let Ok(text) = std::str::from_utf8(plain) {
				return Ok(text.to_owned());
			}
		}
	}
	Err(t!("cookie.keyring", browser = browser.name).into_owned())
}

fn keyring_password(browser: &Chromium) -> Option<Vec<u8>> {
	let run = |program: &str, args: &[&str]| {
		std::process::Command::new(program)
			.args(args)
			.stderr(std::process::Stdio::null())
			.output()
			.ok()
			.filter(|o| o.status.success())
			.map(|o| o.stdout.trim_ascii_end().to_vec())
			.filter(|o| !o.is_empty())
	};
	["kdewallet"]
		.iter()
		.find_map(|wallet| {
			run(
				"kwallet-query",
				&["-r", browser.storage, "-f", browser.wallet_folder, wallet],
			)
		})
		.or_else(|| {
			run(
				"secret-tool",
				&["lookup", "application", browser.application],
			)
		})
}

/// PBKDF2-HMAC-SHA1 with the salt "saltysalt" and one round, cut to an AES-128 key.
fn derive_key(password: &[u8]) -> [u8; 16] {
	let mut salt = b"saltysalt".to_vec();
	salt.extend_from_slice(&1u32.to_be_bytes());
	let mac = hmac_sha1(password, &salt);
	let mut key = [0; 16];
	key.copy_from_slice(&mac[..16]);
	key
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
	use sha1::{Digest, Sha1};
	let mut block = [0u8; 64];
	if key.len() > 64 {
		block[..20].copy_from_slice(&Sha1::digest(key));
	} else {
		block[..key.len()].copy_from_slice(key);
	}
	let pad = |byte: u8| block.map(|b| b ^ byte);
	let mut inner = Sha1::new();
	inner.update(pad(0x36));
	inner.update(message);
	let mut outer = Sha1::new();
	outer.update(pad(0x5c));
	outer.update(inner.finalize());
	let mut out = [0; 20];
	out.copy_from_slice(&outer.finalize());
	out
}

/// AES-128-CBC with an IV of sixteen spaces; `None` when the padding shows a wrong key.
fn cbc_decrypt(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
	if data.is_empty() || !data.len().is_multiple_of(16) {
		return None;
	}
	let cipher = Aes128::new(&Array::from(*key));
	let mut previous = [b' '; 16];
	let mut out = Vec::with_capacity(data.len());
	for chunk in data.as_chunks::<16>().0 {
		let mut block = Array::from(*chunk);
		cipher.decrypt_block(&mut block);
		out.extend(block.iter().zip(previous).map(|(b, p)| b ^ p));
		previous = *chunk;
	}
	let pad = *out.last()? as usize;
	if pad == 0 || pad > 16 || out[out.len() - pad..].iter().any(|&b| b as usize != pad) {
		return None;
	}
	out.truncate(out.len() - pad);
	Some(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hmac_matches_rfc_2202() {
		let mac = hmac_sha1(b"key", b"The quick brown fox jumps over the lazy dog");
		let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
		assert_eq!(hex, "de7c9b85b8b78aa6bc8a7a36f70a90701c9db4d9");
	}

	#[test]
	fn reads_profiles_ini() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		std::fs::write(
			root.join("profiles.ini"),
			"[Install4F96D1932A9F858E]\nDefault=b.default-release\n\n[Profile1]\nName=old\nIsRelative=1\nPath=a.old\n\n[Profile0]\nName=default\nIsRelative=1\nPath=b.default-release\nDefault=1\n",
		)
		.unwrap();
		for name in [
			"a.old",
			"b.default-release",
			"b.default-release-backup-crashrecovery",
		] {
			std::fs::create_dir(root.join(name)).unwrap();
			std::fs::write(root.join(name).join("cookies.sqlite"), b"").unwrap();
		}
		assert_eq!(
			firefox_profiles(root),
			[root.join("b.default-release"), root.join("a.old")]
		);
	}

	#[test]
	fn reads_firefox_cookies() {
		let dir = tempfile::tempdir().unwrap();
		let db = rusqlite::Connection::open(dir.path().join("cookies.sqlite")).unwrap();
		db.execute_batch(
			"CREATE TABLE moz_cookies (name TEXT, value TEXT, host TEXT, lastAccessed INTEGER);
			INSERT INTO moz_cookies VALUES ('session_id', 'old', '.patreon.com', 1000000);
			INSERT INTO moz_cookies VALUES ('session_id', 'new', 'www.patreon.com', 9000000);
			INSERT INTO moz_cookies VALUES ('session_id', 'other', '.example.com', 99000000);",
		)
		.unwrap();
		drop(db);
		let found = firefox_cookie(dir.path(), "patreon.com", "session_id").unwrap();
		assert_eq!(found, Some(("new".to_owned(), 9)));
	}

	#[test]
	fn decrypts_v10() {
		use aes::cipher::BlockCipherEncrypt;
		let key = derive_key(b"peanuts");
		let cipher = Aes128::new(&Array::from(key));
		// "secret" padded to one block, CBC with the space IV.
		let mut block = *b"secret\x0a\x0a\x0a\x0a\x0a\x0a\x0a\x0a\x0a\x0a";
		for (b, iv) in block.iter_mut().zip([b' '; 16]) {
			*b ^= iv;
		}
		let mut array = Array::from(block);
		cipher.encrypt_block(&mut array);
		let mut data = b"v10".to_vec();
		data.extend_from_slice(&array);
		assert_eq!(decrypt(&CHROMIUMS[0], &data, 0).unwrap(), "secret");
	}
}
