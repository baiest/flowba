//! Releases of Flowba on GitHub, read from the public REST API without a
//! token. This is the only place Flowba talks to the internet: it sends
//! nothing but a request for the release list and the files it downloads.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::application::update::{Asset, ReleaseInfo, UpdateError, UpdateSource};

pub const RELEASES_URL: &str = "https://api.github.com/repos/baiest/flowba/releases?per_page=20";

/// Parses `GET /repos/{owner}/{repo}/releases`.
pub fn parse_releases(json: &str) -> Result<Vec<ReleaseInfo>, UpdateError> {
    let value: Value =
        serde_json::from_str(json).map_err(|e| UpdateError::InvalidResponse(e.to_string()))?;
    let Some(list) = value.as_array() else {
        return Err(match value["message"].as_str() {
            Some(message) => UpdateError::Api(message.to_string()),
            None => UpdateError::InvalidResponse("not a list of releases".into()),
        });
    };
    Ok(list
        .iter()
        .filter_map(|r| {
            Some(ReleaseInfo {
                tag: r["tag_name"].as_str()?.to_string(),
                draft: r["draft"].as_bool().unwrap_or(false),
                prerelease: r["prerelease"].as_bool().unwrap_or(false),
                page_url: r["html_url"].as_str().unwrap_or_default().to_string(),
                assets: r["assets"]
                    .as_array()
                    .map(|assets| {
                        assets
                            .iter()
                            .filter_map(|a| {
                                Some(Asset {
                                    name: a["name"].as_str()?.to_string(),
                                    url: a["browser_download_url"].as_str()?.to_string(),
                                    size: a["size"].as_u64().unwrap_or(0),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        })
        .collect())
}

pub struct GitHubReleases {
    agent: ureq::Agent,
}

impl Default for GitHubReleases {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .user_agent(format!("flowba/{}", crate::VERSION))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self { agent }
    }
}

fn net_error(e: ureq::Error) -> UpdateError {
    UpdateError::Network(e.to_string())
}

impl UpdateSource for GitHubReleases {
    fn releases(&self) -> Result<Vec<ReleaseInfo>, UpdateError> {
        parse_releases(&self.text(RELEASES_URL)?)
    }

    fn text(&self, url: &str) -> Result<String, UpdateError> {
        self.agent
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(net_error)?
            .body_mut()
            .read_to_string()
            .map_err(net_error)
    }

    fn download(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<(), UpdateError> {
        let mut response = self.agent.get(url).call().map_err(net_error)?;
        let total = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
        let mut file = std::fs::File::create(dest).map_err(|e| UpdateError::Io(e.to_string()))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| UpdateError::Network(e.to_string()))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| UpdateError::Io(e.to_string()))?;
            done += n as u64;
            progress(done, total);
        }
        file.flush().map_err(|e| UpdateError::Io(e.to_string()))
    }
}
