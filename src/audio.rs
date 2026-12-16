//! What a recording listens to. wf-recorder takes a single source, so the
//! speakers and the microphone together are mixed into a temporary one.

use std::io::ErrorKind;
use std::process::Command;

/// What plays through the default output, in PulseAudio's naming, which
/// PipeWire also understands.
const SPEAKERS: &str = "@DEFAULT_MONITOR@";
/// The silent output that both are played into. Only one recording runs at a
/// time, so a fixed name is enough.
const MIX: &str = "cot_mix";
/// How far the mix may lag behind, in milliseconds.
const LATENCY: u32 = 30;

fn pactl(args: &[&str]) -> Result<String, String> {
    let output = Command::new("pactl").args(args).env("LC_ALL", "C").output().map_err(|e| match e.kind() {
        ErrorKind::NotFound => "recording the microphone needs pactl, from libpulse, which is not installed".to_owned(),
        _ => format!("could not run pactl: {e}"),
    })?;
    if !output.status.success() {
        return Err(format!("pactl {} failed: {}", args[0], String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The default source, unless it is only the monitor of an output, which is
/// what the server falls back to when there is no microphone.
fn microphone(default_source: &str) -> Result<&str, String> {
    if default_source.is_empty() || default_source == "@DEFAULT_SOURCE@" || default_source.ends_with(".monitor") {
        return Err("no microphone was found, so connect one or turn the microphone off".into());
    }
    Ok(default_source)
}

/// The modules that make up a mix, from `pactl list short modules`.
fn mix_modules(list: &str) -> Vec<&str> {
    let ours = [format!("sink_name={MIX}"), format!("sink={MIX}")];
    list.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let (id, _name, args) = (fields.next()?, fields.next()?, fields.next()?);
            args.split_whitespace().any(|arg| ours.iter().any(|our| our == arg)).then_some(id)
        })
        .collect()
}

/// The temporary output. Dropping it removes it.
struct Mix;

impl Mix {
    fn new(sources: &[&str]) -> Result<Mix, String> {
        // A run that was killed leaves its mix behind.
        Mix::remove();
        // Made first, so a failure halfway removes what was set up.
        let mix = Mix;
        pactl(&["load-module", "module-null-sink", &format!("sink_name={MIX}"), "sink_properties=device.description=cot"])?;
        for source in sources {
            pactl(&[
                "load-module",
                "module-loopback",
                &format!("source={source}"),
                &format!("sink={MIX}"),
                &format!("latency_msec={LATENCY}"),
                "source_dont_move=true",
                "sink_dont_move=true",
            ])?;
        }
        Ok(mix)
    }

    fn remove() {
        let Ok(list) = pactl(&["list", "short", "modules"]) else { return };
        // The newest first, so the output goes after what plays into it.
        for id in mix_modules(&list).into_iter().rev() {
            if let Err(e) = pactl(&["unload-module", id]) {
                eprintln!("cot: could not remove the audio mix: {e}");
            }
        }
    }
}

impl Drop for Mix {
    fn drop(&mut self) {
        Mix::remove();
    }
}

/// The source to record. It must outlive the recording.
pub struct Input {
    device: String,
    _mix: Option<Mix>,
}

impl Input {
    /// `None` for a silent recording.
    pub fn open(speakers: bool, mic: bool) -> Result<Option<Input>, String> {
        if !mic {
            return Ok(speakers.then(|| Input { device: SPEAKERS.into(), _mix: None }));
        }
        let source = pactl(&["get-default-source"])?;
        let source = microphone(&source)?;
        if !speakers {
            return Ok(Some(Input { device: source.into(), _mix: None }));
        }
        let output = format!("{}.monitor", pactl(&["get-default-sink"])?);
        let mix = Mix::new(&[&output, source])?;
        Ok(Some(Input { device: format!("{MIX}.monitor"), _mix: Some(mix) }))
    }

    /// The source's name, for wf-recorder.
    pub fn device(&self) -> &str {
        &self.device
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monitor_is_not_a_microphone() {
        assert_eq!(microphone("alsa_input.pci.analog-stereo"), Ok("alsa_input.pci.analog-stereo"));
        for none in ["", "@DEFAULT_SOURCE@", "alsa_output.pci.analog-stereo.monitor"] {
            assert!(microphone(none).is_err(), "{none}");
        }
    }

    #[test]
    fn finds_only_the_modules_of_the_mix() {
        let list = "1\tlibpipewire-module-rt\t{\n            nice.level    = -11\n        }\t\n\
                    7\tmodule-always-sink\t\n\
                    8\tmodule-null-sink\tsink_name=other\n\
                    9\tmodule-null-sink\tsink_name=cot_mix sink_properties=device.description=cot\n\
                    10\tmodule-loopback\tsource=mic sink=cot_mix latency_msec=30\n\
                    11\tmodule-loopback\tsource=mic sink=cot_mix_2\n";
        assert_eq!(mix_modules(list), ["9", "10"]);
    }

    #[test]
    fn without_the_microphone_nothing_is_set_up() {
        assert!(Input::open(false, false).unwrap().is_none());
        assert_eq!(Input::open(true, false).unwrap().unwrap().device(), SPEAKERS);
    }
}
