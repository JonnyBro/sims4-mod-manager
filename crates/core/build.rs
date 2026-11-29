fn main() {
	println!("cargo:rerun-if-changed=locales");
	println!("cargo:rerun-if-env-changed=S4MM_CURSEFORGE_KEY");
}
