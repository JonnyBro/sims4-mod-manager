//! The Mods folder as a tree: folders with totals, files as leaves.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::mods::{ModFile, ModKind, ModList, kind_of};

pub type NodeId = usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
	/// A folder with nothing but one subfolder is shown as one row, like "WW Anims/DLC".
	pub name: String,
	/// Relative to the Mods folder; empty for the root.
	pub path: PathBuf,
	pub parent: Option<NodeId>,
	/// Folders first, then files, each by name.
	pub children: Vec<NodeId>,
	/// Set for files, `None` for folders.
	pub file: Option<ModFile>,
	pub files: usize,
	pub size: u64,
	pub modified: i64,
	pub problems: usize,
	/// Files under the node that are turned off.
	pub disabled: usize,
	pub kind: ModKind,
}

impl Node {
	pub fn is_folder(&self) -> bool {
		self.file.is_none()
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
	/// `nodes[0]` is the Mods folder itself.
	pub nodes: Vec<Node>,
}

impl Default for Tree {
	fn default() -> Self {
		Self::build(&ModList::default())
	}
}

#[derive(Default)]
struct Folder {
	folders: BTreeMap<String, Folder>,
	files: Vec<ModFile>,
}

impl Tree {
	pub const ROOT: NodeId = 0;

	pub fn build(list: &ModList) -> Self {
		let mut root = Folder::default();
		for file in list.mods.iter().flat_map(|m| &m.files) {
			let mut folder = &mut root;
			if let Some(parent) = file.path.parent() {
				for part in parent.components() {
					let name = part.as_os_str().to_string_lossy().into_owned();
					folder = folder.folders.entry(name).or_default();
				}
			}
			folder.files.push(file.clone());
		}
		let mut tree = Self { nodes: Vec::new() };
		tree.add_folder(root, String::new(), PathBuf::new(), None);
		tree
	}

	pub fn root(&self) -> &Node {
		&self.nodes[Self::ROOT]
	}

	/// Every file under `id`, in tree order.
	pub fn files_under(&self, id: NodeId) -> Vec<&ModFile> {
		let mut out = Vec::new();
		let mut stack = vec![id];
		while let Some(id) = stack.pop() {
			let node = &self.nodes[id];
			if let Some(file) = &node.file {
				out.push(file);
			}
			stack.extend(node.children.iter().rev());
		}
		out
	}

	fn add_folder(
		&mut self,
		mut folder: Folder,
		mut name: String,
		mut path: PathBuf,
		parent: Option<NodeId>,
	) -> NodeId {
		while parent.is_some() && folder.files.is_empty() && folder.folders.len() == 1 {
			let Some((child_name, child)) = folder.folders.pop_first() else {
				break;
			};
			name = format!("{name}/{child_name}");
			path.push(&child_name);
			folder = child;
		}
		let id = self.push(Node {
			name,
			path,
			parent,
			children: Vec::new(),
			file: None,
			files: 0,
			size: 0,
			modified: 0,
			problems: 0,
			disabled: 0,
			kind: ModKind::Package(crate::mods::PackageKind::Empty),
		});

		let mut folders: Vec<(String, Folder)> = folder.folders.into_iter().collect();
		folders.sort_by_cached_key(|(name, _)| name.to_lowercase());
		let mut children = Vec::new();
		for (child_name, child) in folders {
			let child_path = self.nodes[id].path.join(&child_name);
			children.push(self.add_folder(child, child_name, child_path, Some(id)));
		}
		let mut files = folder.files;
		files.sort_by_cached_key(|f| f.path.to_string_lossy().to_lowercase());
		for file in files {
			children.push(self.push(Node {
				name: file.name(),
				path: file.path.clone(),
				parent: Some(id),
				children: Vec::new(),
				files: 1,
				size: file.size,
				modified: file.modified,
				problems: usize::from(file.problem.is_some()),
				disabled: usize::from(!file.enabled),
				kind: kind_of([&file]),
				file: Some(file),
			}));
		}

		let kind = kind_of(self.files_in(&children));
		let mut totals = (0, 0, 0, 0, 0);
		for n in children.iter().map(|&c| &self.nodes[c]) {
			totals.0 += n.files;
			totals.1 += n.size;
			totals.2 = totals.2.max(n.modified);
			totals.3 += n.problems;
			totals.4 += n.disabled;
		}
		let node = &mut self.nodes[id];
		(
			node.files,
			node.size,
			node.modified,
			node.problems,
			node.disabled,
		) = totals;
		node.kind = kind;
		node.children = children;
		id
	}

	fn files_in<'a>(&'a self, children: &[NodeId]) -> Vec<&'a ModFile> {
		children.iter().flat_map(|&c| self.files_under(c)).collect()
	}

	fn push(&mut self, node: Node) -> NodeId {
		self.nodes.push(node);
		self.nodes.len() - 1
	}
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;
	use crate::mods::{FileKind, Mod, PackageKind, Problem};

	fn file(path: &str, size: u64, problem: bool) -> ModFile {
		let script = path.ends_with(".ts4script");
		ModFile {
			path: PathBuf::from(path),
			enabled: true,
			kind: Some(if script {
				FileKind::Script {
					modules: 1,
					roots: Vec::new(),
				}
			} else {
				FileKind::Package {
					kind: PackageKind::Cas,
					resources: 1,
				}
			}),
			size,
			modified: size as i64,
			problem: problem.then_some(Problem::TooDeep { depth: 9, max: 5 }),
		}
	}

	fn find<'a>(tree: &'a Tree, path: &str) -> &'a Node {
		tree.nodes
			.iter()
			.find(|n| n.path == Path::new(path))
			.unwrap()
	}

	#[test]
	fn builds_with_totals_and_compact_chains() {
		let list = ModList {
			mods: vec![Mod {
				name: String::new(),
				folder: PathBuf::new(),
				files: vec![
					file("loose.package", 1, false),
					file("WW Anims/DLC/Pack/a.package", 10, false),
					file("WW Anims/DLC/Pack/b.ts4script", 20, true),
					file("WW Anims/DLC/Other/c.package", 5, false),
					file("Hair/h.package", 2, false),
				],
			}],
			other_files: 0,
			resource_cfg: Default::default(),
		};
		let tree = Tree::build(&list);
		let root = tree.root();
		assert_eq!(root.files, 5);
		assert_eq!(root.size, 38);
		assert_eq!(root.problems, 1);
		assert_eq!(root.kind, ModKind::Mixed);

		let names: Vec<&str> = root
			.children
			.iter()
			.map(|&c| tree.nodes[c].name.as_str())
			.collect();
		assert_eq!(names, ["Hair", "WW Anims/DLC", "loose.package"]);

		let dlc = find(&tree, "WW Anims/DLC");
		assert_eq!(dlc.files, 3);
		assert_eq!(dlc.modified, 20);
		let pack = find(&tree, "WW Anims/DLC/Pack");
		assert_eq!(pack.kind, ModKind::Mixed);
		assert_eq!(pack.problems, 1);
		assert_eq!(find(&tree, "Hair").kind, ModKind::Package(PackageKind::Cas));
		assert_eq!(
			tree.files_under(
				tree.nodes
					.iter()
					.position(|n| n.path == Path::new("WW Anims/DLC"))
					.unwrap()
			)
			.len(),
			3
		);
	}

	#[test]
	fn empty_list_has_only_the_root() {
		let tree = Tree::default();
		assert_eq!(tree.nodes.len(), 1);
		assert_eq!(tree.root().files, 0);
	}
}
