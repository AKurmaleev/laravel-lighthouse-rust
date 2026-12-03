//! Reading schema files and resolving `#import` lines.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::error::SchemaError;

/// Read a schema file and every file it `#import`s, recursively, into one SDL string.
///
/// An import line is `#import other.graphql` or a glob such as `#import post/*.graphql`, resolved relative to the
/// importing file. Each file is included once, so import cycles are harmless.
///
/// # Errors
///
/// [`SchemaError::Io`] when a file cannot be read, [`SchemaError::Definition`] when an import matches nothing.
pub fn load_schema_file(path: impl AsRef<Path>) -> Result<String, SchemaError> {
    let mut seen = HashSet::new();
    let mut out = String::new();
    load_into(path.as_ref(), &mut seen, &mut out)?;

    Ok(out)
}

fn load_into(path: &Path, seen: &mut HashSet<PathBuf>, out: &mut String) -> Result<(), SchemaError> {
    let canonical = path.canonicalize().map_err(|source| SchemaError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    if !seen.insert(canonical.clone()) {
        return Ok(());
    }

    let contents = std::fs::read_to_string(&canonical).map_err(|source| SchemaError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let directory = canonical.parent().map(Path::to_path_buf).unwrap_or_default();

    for line in contents.lines() {
        let Some(import) = line.trim().strip_prefix("#import") else {
            out.push_str(line);
            out.push('\n');
            continue;
        };

        let import = import.trim();

        if import.is_empty() {
            continue;
        }

        let files = expand(&directory, import)?;

        if files.is_empty() {
            return Err(SchemaError::definition(format!(
                "The schema import [{import}] in [{}] matches no file.",
                path.display()
            )));
        }

        for file in files {
            load_into(&file, seen, out)?;
        }
    }

    Ok(())
}

/// The files an import names: one path, or the files of a directory matching a `*` pattern in the last segment.
fn expand(directory: &Path, import: &str) -> Result<Vec<PathBuf>, SchemaError> {
    let target = directory.join(import);

    let Some(pattern) = target
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.contains('*'))
    else {
        return Ok(if target.exists() { vec![target] } else { Vec::new() });
    };

    let pattern = pattern.to_owned();
    let parent = target.parent().map(Path::to_path_buf).unwrap_or_default();
    let entries = std::fs::read_dir(&parent).map_err(|source| SchemaError::Io {
        path: parent.clone(),
        source,
    })?;

    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|file| file.is_file())
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| matches(&pattern, name))
        })
        .collect();
    files.sort();

    Ok(files)
}

/// A glob match supporting `*` only.
fn matches(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = name;

    for (index, part) in parts.iter().enumerate() {
        if index == 0 {
            let Some(stripped) = rest.strip_prefix(part) else {
                return false;
            };
            rest = stripped;
        } else if index == parts.len() - 1 {
            return rest.ends_with(part);
        } else if let Some(position) = rest.find(part) {
            rest = &rest[position + part.len()..];
        } else {
            return false;
        }
    }

    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn globs() {
        assert!(matches("*.graphql", "post.graphql"));
        assert!(!matches("*.graphql", "post.gql"));
        assert!(matches("user*.graphql", "users.graphql"));
        assert!(matches("a*b*c", "aXbYc"));
    }
}
