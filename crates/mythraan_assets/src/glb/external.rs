use std::io;

use gltf::{Document, buffer::Source};
use mythraan_core::vfs::DirVfs;
use thiserror::Error;

use super::{
    GlbError, MAX_GLB_BYTES as MAX_SOURCE_BYTES, MeshBudget, StaticModel, buffer_view_bytes,
    buffer_views_fit, document::parse_document, model::bake_scene,
};

/// A static glTF scene with external buffers could not be loaded.
#[derive(Debug, Error)]
pub enum GltfLoadError {
    /// Reading the JSON manifest failed.
    #[error("could not read glTF '{path}': {source}")]
    Read {
        /// Project-relative manifest path.
        path: String,
        /// Underlying mount or I/O failure.
        source: io::Error,
    },
    /// The manifest or its decoded geometry is invalid or unsupported.
    #[error("could not import glTF '{path}': {source}")]
    Decode {
        /// Project-relative manifest path.
        path: String,
        /// Shared static model validation failure.
        source: GlbError,
    },
    /// The manifest and its declared buffer prefixes exceed the source budget.
    #[error("glTF '{path}' exceeds the {limit} byte source budget")]
    SourceBudget {
        /// Project-relative manifest path.
        path: String,
        /// Combined byte limit.
        limit: usize,
    },
    /// A buffer URI cannot be resolved to a project-relative filename.
    #[error("invalid URI {uri:?} for buffer {buffer} in glTF '{path}'")]
    BufferUri {
        /// Project-relative manifest path.
        path: String,
        /// Position in the source buffer array.
        buffer: usize,
        /// URI as declared in the manifest.
        uri: String,
    },
    /// Reading a declared buffer prefix failed.
    #[error("could not read glTF buffer '{path}': {source}")]
    BufferRead {
        /// Resolved project-relative buffer filename.
        path: String,
        /// Underlying mount or I/O failure.
        source: io::Error,
    },
}

/// Imports static geometry from glTF 2.0 JSON and its external buffer files.
///
/// Buffer paths resolve relative to the manifest and stay inside the mount.
/// Each file contributes its declared prefix. The manifest and buffer prefixes
/// share a 16 MiB input limit. Decoded geometry shares the 64 MiB GLB limit.
///
/// # Errors
/// Returns an error for an invalid or unsupported document, an unsafe buffer URI,
/// a missing or truncated file, or an exceeded import budget.
pub fn load_static_model_gltf(mount: &DirVfs, path: &str) -> Result<StaticModel, GltfLoadError> {
    read_gltf_source(mount, path)?.bake(path)
}

pub(super) struct GltfSource {
    pub(super) document: Document,
    pub(super) buffers: Vec<Vec<u8>>,
    pub(super) encoded_bytes: usize,
}

impl GltfSource {
    pub(super) fn view_bytes(&self, index: usize) -> Option<&[u8]> {
        buffer_view_bytes(
            self.document.as_json().buffer_views.get(index)?,
            &self.buffers,
        )
    }

    pub(super) fn bake(&self, path: &str) -> Result<StaticModel, GltfLoadError> {
        bake_scene(&self.document, &self.buffers, &mut MeshBudget::default()).map_err(|source| {
            GltfLoadError::Decode {
                path: path.into(),
                source,
            }
        })
    }
}

pub(super) fn read_gltf_source(mount: &DirVfs, path: &str) -> Result<GltfSource, GltfLoadError> {
    let manifest = mount
        .read_bounded(path, MAX_SOURCE_BYTES)
        .map_err(|source| GltfLoadError::Read {
            path: path.into(),
            source,
        })?;
    let decode = |source| GltfLoadError::Decode {
        path: path.into(),
        source,
    };
    let document = parse_document(&manifest, None, |_| Ok(())).map_err(decode)?;
    let total = document
        .buffers()
        .try_fold(manifest.len(), |total, buffer| {
            total.checked_add(buffer.length())
        });
    let Some(encoded_bytes) = total.filter(|&total| total <= MAX_SOURCE_BYTES) else {
        return Err(GltfLoadError::SourceBudget {
            path: path.into(),
            limit: MAX_SOURCE_BYTES,
        });
    };
    let buffers = document
        .buffers()
        .map(|buffer| {
            let Source::Uri(uri) = buffer.source() else {
                return Err(decode(GlbError::Unsupported(
                    "an external buffer URI is required",
                )));
            };
            if buffer.length() == 0 {
                return Err(decode(GlbError::Geometry(
                    "external buffer.byteLength must be positive",
                )));
            }
            let path = resolve_uri(path, uri).ok_or_else(|| GltfLoadError::BufferUri {
                path: path.into(),
                buffer: buffer.index(),
                uri: uri.into(),
            })?;
            mount
                .read_prefix(&path, buffer.length())
                .map_err(|source| GltfLoadError::BufferRead { path, source })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !buffer_views_fit(&document, &buffers) {
        return Err(decode(GlbError::Geometry(
            "buffer view outside its declared buffer",
        )));
    }
    Ok(GltfSource {
        document,
        buffers,
        encoded_bytes,
    })
}

pub(super) fn resolve_uri(manifest: &str, uri: &str) -> Option<String> {
    if uri.contains(['?', '#']) {
        return None;
    }
    let mut names: Vec<_> = manifest
        .rsplit_once('/')
        .into_iter()
        .flat_map(|(parent, _)| parent.split('/'))
        .map(str::to_owned)
        .collect();
    let mut components = uri.split('/');
    let file = decode_component(components.next_back()?)?;
    if matches!(file.as_str(), "." | "..") {
        return None;
    }
    for component in components {
        let name = decode_component(component)?;
        match name.as_str() {
            "." => {}
            ".." => {
                names.pop()?;
            }
            _ => names.push(name),
        }
    }
    names.push(file);
    Some(names.join("/"))
}

fn decode_component(component: &str) -> Option<String> {
    let mut decoded = Vec::with_capacity(component.len());
    let mut bytes = component.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok().filter(|name| {
        !name.is_empty() && !name.contains(['/', '\\', ':']) && !name.chars().any(char::is_control)
    })
}

#[cfg(test)]
mod tests {
    use super::resolve_uri;

    #[test]
    fn resolves_external_uri_relative_to_the_manifest_and_decodes_once() {
        assert_eq!(
            resolve_uri(
                "models/props/model.gltf",
                "../geometry/./caf%C3%A9%20shape%2523.bin"
            ),
            Some("models/geometry/café shape%23.bin".into())
        );
        assert_eq!(resolve_uri("model.gltf", "a+b.bin"), Some("a+b.bin".into()));
    }

    #[test]
    fn rejects_absolute_remote_ambiguous_and_out_of_mount_buffer_uris() {
        for uri in [
            "",
            "/x.bin",
            "//server/x.bin",
            "http://server/x.bin",
            "file:x.bin",
            "data:application/octet-stream;base64,AA==",
            "C:/x.bin",
            "C%3a/x.bin",
            "\\x.bin",
            "a//x.bin",
            "../x.bin",
            "%2e%2e/x.bin",
            "..%2fx.bin",
            "a%5cx.bin",
            "x.bin?offset=1",
            "x.bin#buffer",
            "x%00.bin",
            "x%ff.bin",
            "x%.bin",
            "x%zz.bin",
            "a/.",
            "a/..",
            "a/",
        ] {
            assert_eq!(resolve_uri("model.gltf", uri), None, "{uri:?}");
        }
        assert_eq!(resolve_uri("models/model.gltf", "../../x.bin"), None);
    }
}
