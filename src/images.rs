// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Resolve Markdown image URLs beside the document, independently of the process cwd.
use gpui_kit::{Image, ImageFormat, ImageSource, SharedUri};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
};
use url::Url;

#[derive(Clone, Default)]
pub struct Images(Arc<Mutex<VecDeque<(SharedUri, Arc<Image>)>>>);

impl Images {
    pub fn resolve(&self, directory: &Path, uri: &SharedUri) -> ImageSource {
        if uri.starts_with("data:") {
            let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, image)) = cache.iter().find(|(key, _)| key == uri) {
                return image.clone().into();
            }
            if let Some(image) = embedded(uri) {
                // Keep repeated renders cheap without retaining unbounded embedded images.
                let max_bytes = 8 * 1024 * 1024;
                if uri.len() <= max_bytes {
                    while cache.len() >= 16
                        || cache.iter().map(|(key, _)| key.len()).sum::<usize>() + uri.len()
                            > max_bytes
                    {
                        cache.pop_front();
                    }
                    cache.push_back((uri.clone(), image.clone()));
                }
                return image.into();
            }
        }
        local_path(directory, uri).map_or_else(|| uri.clone().into(), ImageSource::from)
    }
}

fn local_path(directory: &Path, uri: &str) -> Option<std::path::PathBuf> {
    let url = Url::parse(uri)
        .or_else(|_| {
            Url::from_directory_path(directory)
                .map_err(|_| url::ParseError::RelativeUrlWithoutBase)?
                .join(uri)
        })
        .ok()?;
    (url.scheme() == "file")
        .then(|| url.to_file_path().ok())
        .flatten()
}

fn embedded(uri: &str) -> Option<Arc<Image>> {
    let data = data_url::DataUrl::process(uri).ok()?;
    let mime = data.mime_type();
    let format = ImageFormat::from_mime_type(&format!("{}/{}", mime.type_, mime.subtype))?;
    let (bytes, _) = data.decode_to_vec().ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

    #[test]
    fn local_images_follow_document_paths_and_url_escaping() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("docs");
        for (uri, expected) in [
            ("screenshots/read.png", base.join("screenshots/read.png")),
            (
                "../assets/hello%20world.png",
                dir.path().join("assets/hello world.png"),
            ),
            ("caf%C3%A9%23one.svg", base.join("café#one.svg")),
            ("photo.jpg?raw=true#preview", base.join("photo.jpg")),
        ] {
            assert_eq!(local_path(&base, uri), Some(expected));
        }
        let absolute = dir.path().join("a picture.png");
        assert_eq!(
            local_path(&base, absolute.to_str().unwrap()),
            Some(absolute.clone())
        );
        assert_eq!(
            local_path(&base, Url::from_file_path(&absolute).unwrap().as_str()),
            Some(absolute)
        );
        assert!(local_path(&base, "https://example.com/photo.png").is_none());
        assert!(local_path(&base, "data:image/png;base64,AA==").is_none());
    }

    #[test]
    fn embedded_images_are_cached_and_invalid_images_do_not_panic() {
        let resolver = Images::default();
        let uri = SharedUri::from(PNG);
        let ImageSource::Image(first) = resolver.resolve(Path::new("/"), &uri) else {
            panic!("embedded PNG")
        };
        let ImageSource::Image(second) = resolver.resolve(Path::new("/"), &uri) else {
            panic!("cached PNG")
        };
        assert!(Arc::ptr_eq(&first, &second));
        assert!(embedded("data:image/png;base64,not*base64").is_none());
        assert!(embedded("data:text/plain;base64,aGVsbG8=").is_none());
    }
}
