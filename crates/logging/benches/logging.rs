use std::hint::black_box;
use std::io;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use criterion::{Criterion, criterion_group, criterion_main};
use kiban_logging::{Channel, Logger, Message, Severity, Verbosity, plain_listener, strip};

const MARKUP: &str = "[bold red]error[/] in [blue]net[/] after [[3]] tries";

fn listening() -> (Logger, Arc<Channel>) {
    let logger = Logger::default();
    logger.listen(plain_listener(io::sink(), Verbosity::Brief), &[]);
    let channel = logger.channel("bench");
    (logger, channel)
}

fn markup(c: &mut Criterion) {
    let logger = Logger::default();
    let slot = Arc::new(Mutex::new(None));
    let sink = slot.clone();
    logger.listen(
        move |m: &Message| *sink.lock().unwrap() = Some(m.clone()),
        &[],
    );
    logger.channel("bench").info(MARKUP);
    logger.flush();
    let message = slot.lock().unwrap().take().unwrap();

    c.bench_function("markup/strip", |b| b.iter(|| strip(black_box(MARKUP))));
    c.bench_function("markup/ansi", |b| b.iter(|| black_box(&message).ansi()));
}

fn log(c: &mut Criterion) {
    let silent = Logger::default().channel("bench");
    c.bench_function("log/no_listener", |b| {
        b.iter(|| silent.info(black_box("a plain message")))
    });

    let (logger, channel) = listening();
    channel.set_level(Severity::Error);
    c.bench_function("log/disabled", |b| {
        b.iter(|| {
            channel.log_fmt(
                Severity::Debug,
                format_args!("{} took {} ms", black_box("query"), 12),
            )
        })
    });
    channel.set_level(Severity::Debug);

    c.bench_function("log/plain", |b| {
        b.iter_custom(|iters| {
            let start = Instant::now();
            for _ in 0..iters {
                channel.info(black_box("a plain message"));
            }
            logger.flush();
            start.elapsed()
        })
    });
    c.bench_function("log/formatted", |b| {
        b.iter_custom(|iters| {
            let start = Instant::now();
            for _ in 0..iters {
                channel.log_fmt(
                    Severity::Info,
                    format_args!("{} took {} ms", black_box("query"), 12),
                );
            }
            logger.flush();
            start.elapsed()
        })
    });
    c.bench_function("log/4_threads", |b| {
        b.iter_custom(|iters| {
            let start = Instant::now();
            thread::scope(|scope| {
                for worker in 0..4 {
                    let channel = &channel;
                    scope.spawn(move || {
                        for _ in (worker..iters).step_by(4) {
                            channel.info(black_box("a plain message"));
                        }
                    });
                }
            });
            logger.flush();
            start.elapsed()
        })
    });
}

criterion_group!(benches, markup, log);
criterion_main!(benches);
