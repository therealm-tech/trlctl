//! Container image references, read as the container runtime pulls them.

use std::fmt;

const DOCKER_HUB: &str = "docker.io";

/// An image reference with Docker Hub's implicit parts filled in:
/// `nginx` is `docker.io/library/nginx:latest`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Image {
    pub registry: String,
    pub repository: String,
    /// `latest` when the reference names neither a tag nor a digest.
    pub tag: Option<String>,
    /// `<algorithm>:<hex>`, only when the reference names one.
    pub digest: Option<String>,
}

impl Image {
    /// `None` for an empty reference.
    #[must_use]
    pub fn parse(reference: &str) -> Option<Self> {
        let reference = reference.trim();
        if reference.is_empty() {
            return None;
        }
        let (rest, digest) = match reference.split_once('@') {
            Some((rest, digest)) => (rest, Some(digest.to_owned())),
            None => (reference, None),
        };
        let (name, tag) = match rest.rsplit_once(':') {
            Some((name, tag)) if !tag.contains('/') => (name, Some(tag.to_owned())),
            _ => (rest, None),
        };
        let (registry, repository) = match name.split_once('/') {
            Some((first, path)) if is_registry(first) => (first, path.to_owned()),
            _ => (DOCKER_HUB, name.to_owned()),
        };
        let registry = if registry == "index.docker.io" {
            DOCKER_HUB
        } else {
            registry
        };
        let repository = if registry == DOCKER_HUB && !repository.contains('/') {
            format!("library/{repository}")
        } else {
            repository
        };
        let tag = tag.or_else(|| digest.is_none().then(|| "latest".to_owned()));
        Some(Self {
            registry: registry.to_owned(),
            repository,
            tag,
            digest,
        })
    }

    /// `<registry>/<repository>`.
    #[must_use]
    pub fn name(&self) -> String {
        format!("{}/{}", self.registry, self.repository)
    }

    /// The `CycloneDX` hash of the digest, for the algorithms `CycloneDX` names.
    #[must_use]
    pub fn hash(&self) -> Option<(&'static str, &str)> {
        let (algorithm, hex) = self.digest.as_deref()?.split_once(':')?;
        let (name, length) = match algorithm {
            "sha256" => ("SHA-256", 64),
            "sha384" => ("SHA-384", 96),
            "sha512" => ("SHA-512", 128),
            _ => return None,
        };
        (hex.len() == length && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some((name, hex))
    }

    /// The `pkg:oci` package URL, which needs the digest.
    #[must_use]
    pub fn purl(&self) -> Option<String> {
        let digest = self.digest.as_deref()?;
        let last = self
            .repository
            .rsplit('/')
            .next()
            .unwrap_or(&self.repository);
        let mut purl = format!(
            "pkg:oci/{}@{}?repository_url={}",
            last.to_lowercase(),
            digest.replace(':', "%3A"),
            self.name()
        );
        if let Some(tag) = &self.tag {
            purl.push_str("&tag=");
            purl.push_str(tag);
        }
        Some(purl)
    }
}

impl fmt::Display for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name())?;
        if let Some(tag) = &self.tag {
            write!(f, ":{tag}")?;
        }
        if let Some(digest) = &self.digest {
            write!(f, "@{digest}")?;
        }
        Ok(())
    }
}

/// Whether the first component of a reference names a registry rather than
/// a Docker Hub namespace, as the container runtimes decide it.
fn is_registry(component: &str) -> bool {
    component.contains(['.', ':']) || component == "localhost"
}

#[cfg(test)]
mod tests {
    use super::Image;

    const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn shown(reference: &str) -> String {
        Image::parse(reference).unwrap().to_string()
    }

    #[test]
    fn fills_in_docker_hub_and_latest() {
        assert_eq!(shown("nginx"), "docker.io/library/nginx:latest");
        assert_eq!(
            shown("traefik/whoami:v1.11"),
            "docker.io/traefik/whoami:v1.11"
        );
        assert_eq!(
            shown("index.docker.io/nginx:1"),
            "docker.io/library/nginx:1"
        );
    }

    #[test]
    fn reads_a_registry_with_a_port() {
        let image = Image::parse("localhost:5000/team/app:1.2").unwrap();
        assert_eq!(image.name(), "localhost:5000/team/app");
        assert_eq!(image.tag.as_deref(), Some("1.2"));
        let image = Image::parse("registry.example.com:5000/app").unwrap();
        assert_eq!(image.to_string(), "registry.example.com:5000/app:latest");
    }

    #[test]
    fn keeps_a_digest_without_inventing_a_tag() {
        let image = Image::parse(&format!("ghcr.io/org/app@{DIGEST}")).unwrap();
        assert_eq!(image.tag, None);
        assert_eq!(image.hash().unwrap().0, "SHA-256");
        assert_eq!(
            image.purl().unwrap(),
            "pkg:oci/app@sha256%3A0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef?repository_url=ghcr.io/org/app"
        );
        let tagged = Image::parse(&format!("ghcr.io/org/App:1@{DIGEST}")).unwrap();
        assert!(tagged.purl().unwrap().starts_with("pkg:oci/app@"));
        assert!(tagged.purl().unwrap().ends_with("&tag=1"));
    }

    #[test]
    fn gives_no_purl_or_hash_without_a_digest() {
        let image = Image::parse("quay.io/org/app:1").unwrap();
        assert_eq!(image.purl(), None);
        assert_eq!(image.hash(), None);
        assert_eq!(Image::parse("app@sha256:abc").unwrap().hash(), None);
    }

    #[test]
    fn ignores_an_empty_reference() {
        assert_eq!(Image::parse("  "), None);
    }
}
