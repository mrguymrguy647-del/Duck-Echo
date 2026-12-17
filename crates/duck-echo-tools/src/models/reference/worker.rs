//! Single-use, offline VoxCPM2 adapter. Only host configuration selects code.
use super::*;
use crate::ear_net::Cancel;
use crate::models::preview::{self, Budget, Runtime};
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const RUNTIME: Runtime = Runtime {
    python: "DUCK_ECHO_CLONE_PYTHON",
    adapter: concat!(
        include_str!("../bootstrap.py"),
        "\n",
        include_str!("deployment.py"),
        "\n",
        include_str!("voxcpm2.py")
    ),
    unavailable: missing,
};
fn missing() -> Value {
    err("provider_missing","provider","Stage and seal the dedicated offline VoxCPM2 runtime. Check its device and exclusive use settings.")
}
fn capacity() -> Value {
    err(
        "capacity",
        "memory",
        "Check free host RAM (12288 MiB CPU or 8192 MiB CUDA) and CUDA memory (7168 MiB).",
    )
}
pub(super) struct Output {
    pub wavs: Vec<Vec<u8>>,
    pub metrics: Value,
}

fn event(out: &mut impl BufRead) -> Result<Value> {
    let val: Value = preview::line(out)?;
    if let Some(reason) = val["error"].as_str() {
        return Err(match reason{
            "manifest"=>err("manifest_mismatch","provider","Check the trusted deployment digest, assets, tokenizer and isolated Python environment."),
            "gpu"=>err("gpu_unavailable","device","Check the selected GPU, driver and CUDA-enabled Torch installation."),
            "capacity"=>capacity(),
            "reference"=>integrity(),
            "runtime"=>missing(),
            "output"=>err("bad_output","provider","Check provider output shape, duration and finite samples."),
            _=>err("provider_failed","provider","Check the local provider and requested line lengths."),
        });
    }
    Ok(val)
}

fn room(mib: Option<u64>, device: &str) -> Result<u64> {
    mib.filter(|v| *v >= if device == "cpu" { 12288 } else { 8192 })
        .ok_or_else(capacity)
}
fn hex(v: &str, n: usize) -> bool {
    v.len() == n
        && v.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

struct Exchange<'a> {
    started: Instant,
    device: &'a str,
    seal: &'a str,
    progress: &'a AtomicUsize,
    count: usize,
}

impl Exchange<'_> {
    fn read(&self, out: &mut impl BufRead, available: u64) -> Result<Output> {
        let meta = event(out)?;
        let revision = meta["revision"]
            .as_str()
            .filter(|s| hex(s, 40))
            .ok_or_else(preview::crashed)?;
        self.progress.store(2, Ordering::Relaxed);
        let ready = event(out)?;
        let dtype = ready["dtype"]
            .as_str()
            .filter(|d| {
                matches!(
                    *d,
                    "float32" | "float16" | "bfloat16" | "bf16" | "fp16" | "fp32"
                )
            })
            .ok_or_else(preview::crashed)?;
        self.progress.store(3, Ordering::Relaxed);
        let loaded_ms = self.started.elapsed().as_millis();
        let mut wavs = Vec::with_capacity(self.count);
        let mut timings = Vec::new();
        let mut duration = Duration::ZERO;
        let mut previous = Duration::ZERO;
        for i in 0..self.count {
            let header = event(out)?;
            let size = header["bytes"]
                .as_u64()
                .filter(|x| (44..=5_760_044).contains(x))
                .ok_or_else(preview::crashed)?;
            let ms = header["ms"]
                .as_u64()
                .filter(|x| *x <= 300_000)
                .ok_or_else(preview::crashed)?;
            let mut wav = vec![0; size as usize];
            out.read_exact(&mut wav).map_err(|_| preview::crashed())?;
            let (mono, rate, frames) = wav::check(&wav, false)?;
            let seconds = f64::from(frames) / f64::from(rate);
            duration += Duration::from_secs_f64(seconds);
            if duration > Duration::from_secs(60) {
                return Err(err(
                    "duration",
                    "lines",
                    "Keep the combined takes within 60 seconds.",
                ));
            }
            let elapsed = self.started.elapsed();
            timings.push(json!({"inference_ms":ms,"arrival_delta_ms":(elapsed-previous).as_millis(),"rtf":ms as f64/1000./seconds}));
            previous = elapsed;
            wavs.push(mono);
            self.progress.store(4 + i, Ordering::Relaxed);
        }
        let end = event(out)?;
        let ram = end["peak_mib"].as_u64().ok_or_else(preview::crashed)?;
        let gpu = |key: &str| -> Result<Option<u64>> {
            if self.device == "cpu" {
                Ok(None)
            } else {
                end[key].as_u64().map(Some).ok_or_else(preview::crashed)
            }
        };
        let allocated = gpu("cuda_peak_allocated_mib")?;
        let reserved = gpu("cuda_peak_reserved_mib")?;
        if !out.fill_buf().map_err(|_| preview::crashed())?.is_empty() {
            return Err(preview::crashed());
        }
        Ok(Output {
            wavs,
            metrics: json!({"device":self.device,"dtype":dtype,"provider_version":"2.0.3",
            "revision":revision,"deployment_sha256":self.seal,"seed":56,"cfg":2.0,"steps":10,"max_len":1024,
            "available_mib":available,"loaded_ms":loaded_ms,"lines":timings,"peak_mib":ram,
            "cuda_peak_allocated_mib":allocated,"cuda_peak_reserved_mib":reserved}),
        })
    }
}

pub(super) fn generate(
    store: &Store<'_>,
    record: &Profile,
    path: &Path,
    job: &client::Job,
    projects: &[PathBuf],
    cancel: &Cancel,
    progress: &AtomicUsize,
) -> Result<Output> {
    let started = Instant::now();
    let budget = Budget {
        cancel: cancel.clone(),
        deadline: started + Duration::from_secs(300),
    };
    budget.check()?;
    progress.store(1, Ordering::Relaxed);
    let setting = |k| std::env::var(k).map_err(|_| missing());
    let device = setting("DUCK_ECHO_CLONE_DEVICE")?;
    let seal = setting("DUCK_ECHO_CLONE_SHA256")?;
    let folder = PathBuf::from(setting("DUCK_ECHO_VOXCPM2_DIR")?);
    let python = PathBuf::from(setting(RUNTIME.python)?);
    if setting("DUCK_ECHO_CLONE_EXCLUSIVE")? != "1"
        || !hex(&seal, 64)
        || !matches!(device.as_str(), "cuda" | "cpu")
        || !plain_dir(&folder)
        || !plain_file(&python)
    {
        return Err(missing());
    }
    let model = folder.canonicalize().map_err(|_| missing())?;
    let runtime = python
        .ancestors()
        .nth(2)
        .ok_or_else(missing)?
        .canonicalize()
        .map_err(|_| missing())?;
    if overlaps(&model, &runtime)
        || projects
            .iter()
            .chain(std::iter::once(&store.0.to_path_buf()))
            .any(|root| {
                root.canonicalize()
                    .map_or(true, |p| overlaps(&p, &model) || overlaps(&p, &runtime))
            })
    {
        return Err(missing());
    }
    let cache = tempfile::Builder::new()
        .prefix(".cache-")
        .tempdir_in(store.0)
        .map_err(io_error)?;
    let transcript = if job.transcript_assisted {
        record.exact_transcript.as_deref()
    } else {
        None
    };
    let body = serde_json::to_vec(&json!({"model":folder,"seal":seal,"device":device,
        "reference":path.to_str().ok_or_else(missing)?,"reference_digest":record.sha256,
        "cache":cache.path().to_str().ok_or_else(missing)?,"transcript":transcript,
        "lines":job.lines.iter().map(|l|l.direction.prompt(&l.text)).collect::<Vec<_>>() }))
    .map_err(|_| missing())?;
    if body.len() >= 32768 {
        return Err(missing());
    }
    let exchange = Exchange {
        started,
        device: &device,
        seal: &seal,
        progress,
        count: job.lines.len(),
    };
    let mut next = started;
    let active = || {
        if Instant::now() >= next {
            store.current(&job.pin)?;
            next = Instant::now() + Duration::from_millis(80);
        }
        Ok(())
    };
    let (_, reply) = preview::supervise_while(
        store.0,
        projects,
        &RUNTIME,
        &budget,
        active,
        |mut input, output| {
            let mut out = BufReader::new(output);
            input.write_all(b"?").map_err(|_| preview::crashed())?;
            let available = room(preview::line(&mut out)?, &device)?;
            input.write_all(&body).map_err(|_| preview::crashed())?;
            drop(input);
            exchange.read(&mut out, available)
        },
    )?;
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuse_unreported_or_low_memory_and_gpu_errors() {
        for (device, limit) in [("cpu", 12288), ("cuda", 8192)] {
            assert!(room(None, device).is_err());
            assert!(room(Some(limit - 1), device).is_err());
            assert_eq!(room(Some(limit), device).unwrap(), limit);
        }
        for (input, code) in [
            ("gpu", "gpu_unavailable"),
            ("capacity", "capacity"),
            ("manifest", "manifest_mismatch"),
            ("secret", "provider_failed"),
        ] {
            let msg = format!("{{\"error\":\"{input}\"}}\n");
            let r = event(&mut msg.as_bytes()).unwrap_err();
            assert_eq!(r["errors"][0]["code"], code);
            assert!(!r.to_string().contains("secret"));
        }
    }
    #[test]
    fn bounded_pipe_accepts_complete_batches_only() {
        let progress = AtomicUsize::new(1);
        let x = Exchange {
            started: Instant::now(),
            device: "cpu",
            seal: "test",
            progress: &progress,
            count: 1,
        };
        let header = format!(
            "{{\"revision\":\"{}\"}}\n{{\"dtype\":\"float32\"}}\n",
            "a".repeat(40)
        );
        for bad in [
            "",
            "{}\n",
            "{\"bytes\":6000000,\"ms\":5}\n",
            "{\"bytes\":8000,\"ms\":5}\nshort",
        ] {
            assert!(x
                .read(&mut format!("{header}{bad}").as_bytes(), 12345)
                .is_err());
        }
        let wav = super::super::tests::fixture(1, 1, 1000);
        let mut message = format!("{header}{{\"bytes\":{},\"ms\":250}}\n", wav.len()).into_bytes();
        message.extend(wav);
        message.extend(b"{\"peak_mib\":4321}\n");
        let output = x.read(&mut &message[..], 12345).unwrap();
        assert_eq!(output.metrics["lines"][0]["rtf"], 0.25);
        message.push(1);
        assert!(x.read(&mut &message[..], 12345).is_err());
    }
}
