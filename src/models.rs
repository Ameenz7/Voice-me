//! The model files: what is installed, and downloading them from Hugging Face with the user's account.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};

pub const BACKBONE: &str = "neutts-backbone-q8_0.gguf";
pub const DECODER: &str = "neutts-decoder-q8_0.gguf";
pub const ENCODER: &str = "neutts-voice-encoder-q8_0.gguf";
pub const PAGE: &str = "https://huggingface.co/neuphonic/neutts-mini-1";
pub const TOKENS_PAGE: &str = "https://huggingface.co/settings/tokens";
/// The commit that runtime 2.1.0 was released with.
const BASE: &str = "https://huggingface.co/neuphonic/neutts-mini-1/resolve/0d00c58515ae2063ef41a9781a64005a0bab6ed0";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// Speech and cloning.
    Core,
    /// The dictionary that Japanese text needs.
    Japanese,
}

impl Part {
    fn wants(self, path: &str) -> bool {
        match self {
            Part::Core => [BACKBONE, DECODER, ENCODER].contains(&path),
            Part::Japanese => path.starts_with("japanese/"),
        }
    }

    pub fn is_installed(self, dir: &Path) -> bool {
        match self {
            Part::Core => [BACKBONE, DECODER, ENCODER].iter().all(|f| dir.join(f).is_file()),
            Part::Japanese => ["sys.dic", "matrix.bin", "char.bin", "unk.dic"]
                .iter()
                .all(|f| dir.join("japanese").join(f).is_file()),
        }
    }
}

fn saved_token_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("HF_TOKEN_PATH") {
        return Some(path.into());
    }
    let home = std::env::var_os("HF_HOME").map(PathBuf::from);
    Some(home.or_else(|| Some(dirs::cache_dir()?.join("huggingface")))?.join("token"))
}

/// The token of `HF_TOKEN` or `hf auth login`, if there is one.
pub fn saved_token() -> Option<String> {
    let token = std::env::var("HF_TOKEN").ok().filter(|t| !t.trim().is_empty());
    let token = token.or_else(|| fs::read_to_string(saved_token_path()?).ok())?;
    let token = token.trim().to_owned();
    (!token.is_empty()).then_some(token)
}

type Response = ureq::http::Response<ureq::Body>;

fn get(agent: &ureq::Agent, path: &str, token: &str, from: u64) -> Result<Response> {
    let mut request =
        agent.get(format!("{BASE}/{path}")).header("Authorization", format!("Bearer {token}"));
    if from > 0 {
        request = request.header("Range", format!("bytes={from}-"));
    }
    let response = request.call().map_err(|e| anyhow!("can't reach Hugging Face: {e}"))?;
    match response.status().as_u16() {
        200 | 206 | 416 => Ok(response),
        401 => bail!("Hugging Face didn't accept this token. Check it and try again."),
        403 => bail!(
            "This account hasn't accepted the model's terms yet. Accept them on the model page, then try again."
        ),
        code => bail!("Hugging Face answered with an error ({code}). Try again later."),
    }
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Lines of `<sha256>  ./<path>`.
fn parse_sums(text: &str, part: Part) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (sum, path) = line.split_once(char::is_whitespace)?;
            let path = path.trim_start().trim_start_matches('*').trim_start_matches("./");
            let safe = !path.split('/').any(|p| p == ".." || p.is_empty());
            (sum.len() == 64 && safe && part.wants(path)).then(|| (sum.to_owned(), path.to_owned()))
        })
        .collect()
}

/// Downloads what is missing and checks every file. An interrupted download continues where it stopped.
/// `progress` gets the bytes so far and the total.
pub fn download(
    dir: &Path,
    part: Part,
    token: &str,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .into();
    let sums = get(&agent, "SHA256SUMS", token, 0)?.body_mut().read_to_string()?;
    let files = parse_sums(&sums, part);
    if files.is_empty() {
        bail!("the model's file list is empty");
    }

    let mut missing = Vec::new();
    for (sum, path) in files {
        let target = dir.join(&path);
        if !target.is_file() || sha256(&target)? != sum {
            missing.push((sum, path, target));
        }
    }
    // For the progress only: a size that can't be found out is counted as it arrives.
    let mut sizes = vec![0u64; missing.len()];
    for (size, (_, path, _)) in sizes.iter_mut().zip(&missing) {
        let response = agent
            .head(format!("{BASE}/{path}"))
            .header("Authorization", format!("Bearer {token}"))
            .call();
        *size = response
            .ok()
            .and_then(|r| r.headers().get("content-length")?.to_str().ok()?.parse().ok())
            .unwrap_or(0);
    }
    let total: u64 = sizes.iter().sum();
    let mut before = 0;
    for ((sum, path, target), size) in missing.into_iter().zip(sizes) {
        fs::create_dir_all(target.parent().unwrap_or(dir))?;
        let partial = target.with_file_name(format!(
            ".{}.part",
            target.file_name().unwrap_or_default().to_string_lossy()
        ));
        let mut have = fs::metadata(&partial).map_or(0, |m| m.len());
        let mut response = get(&agent, &path, token, have)?;
        if response.status().as_u16() == 416 {
            // The part is already whole, or too long: the checksum below tells which.
        } else {
            let resumed = response.status().as_u16() == 206;
            if !resumed {
                have = 0;
            }
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .append(resumed)
                .truncate(!resumed)
                .open(&partial)?;
            let mut body = response.body_mut().as_reader();
            let mut block = vec![0u8; 1 << 16];
            loop {
                if cancel.load(Ordering::Acquire) {
                    bail!("the download was cancelled");
                }
                let n = body
                    .read(&mut block)
                    .context("the connection was lost; try again to continue")?;
                if n == 0 {
                    break;
                }
                file.write_all(&block[..n]).context("can't save the model; is the disk full?")?;
                have += n as u64;
                progress(before + have, total.max(before + have));
            }
            file.sync_all()?;
        }
        if sha256(&partial)? != sum {
            let _ = fs::remove_file(&partial);
            bail!("a downloaded file was damaged; try again");
        }
        fs::rename(&partial, &target)?;
        before += size;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_right_files() {
        let sum = "a".repeat(64);
        let text = format!(
            "{sum}  ./{BACKBONE}\n{sum}  ./x.mlmodelc/weight.bin\n{sum}  ./japanese/sys.dic\n{sum}  ./japanese/../../evil\n"
        );
        let names = |part| parse_sums(&text, part).into_iter().map(|(_, p)| p).collect::<Vec<_>>();
        assert_eq!(names(Part::Core), [BACKBONE]);
        assert_eq!(names(Part::Japanese), ["japanese/sys.dic"]);
    }
}
