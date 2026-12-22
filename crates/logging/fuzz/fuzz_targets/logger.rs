#![no_main]

use std::sync::{Arc, Mutex};

use kiban_logging::{Logger, Message, Severity};
use libfuzzer_sys::fuzz_target;

const CHANNELS: [&str; 3] = ["net", "db", "ui"];
const SEVERITIES: [Severity; 5] = [
    Severity::Debug,
    Severity::Info,
    Severity::Warning,
    Severity::Error,
    Severity::Critical,
];

type Lines = Vec<(String, Severity, String)>;

struct Model {
    mask: u8,
    removed: bool,
    want: Lines,
    got: Arc<Mutex<Lines>>,
}

fuzz_target!(|ops: &[u8]| {
    let logger = Logger::default();
    let channels = CHANNELS.map(|name| logger.channel(name));
    let mut levels = [Severity::Debug; 3];
    let mut listeners = Vec::new();
    let mut models: Vec<Model> = Vec::new();

    for (step, op) in ops.as_chunks::<3>().0.iter().enumerate() {
        let channel = usize::from(op[1]) % CHANNELS.len();
        let severity = SEVERITIES[usize::from(op[2]) % SEVERITIES.len()];
        match op[0] % 5 {
            0 => {
                channels[channel].set_level(severity);
                levels[channel] = severity;
            }
            1 if models.len() < 8 => {
                let mask = op[1] & 0b111;
                let wanted: Vec<_> = (0..CHANNELS.len())
                    .filter(|i| mask & (1 << i) != 0)
                    .map(|i| &*channels[i])
                    .collect();
                let got = Arc::<Mutex<Lines>>::default();
                let sink = got.clone();
                listeners.push(logger.listen(
                    move |m: &Message| {
                        sink.lock()
                            .unwrap()
                            .push((m.channel.to_string(), m.severity, m.text()));
                    },
                    &wanted,
                ));
                models.push(Model {
                    mask,
                    removed: false,
                    want: Vec::new(),
                    got,
                });
            }
            2 if !models.is_empty() => {
                let i = usize::from(op[1]) % models.len();
                listeners[i].remove();
                models[i].removed = true;
            }
            3 => logger.flush(),
            _ => {
                let text = step.to_string();
                channels[channel].log(severity, &text);
                if severity >= levels[channel] {
                    for model in models.iter_mut().filter(|m| !m.removed) {
                        if model.mask == 0 || model.mask & (1 << channel) != 0 {
                            model
                                .want
                                .push((CHANNELS[channel].to_owned(), severity, text.clone()));
                        }
                    }
                }
            }
        }
    }

    logger.flush();
    for model in &models {
        assert_eq!(*model.got.lock().unwrap(), model.want);
    }
});
