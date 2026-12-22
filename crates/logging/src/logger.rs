use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread::{self, ThreadId};

use crate::channel::{Channel, Message};

const QUEUE_SIZE: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Continue,
    Panic,
    Abort,
}

pub(crate) type Listener = Box<dyn Fn(&Message) + Send + Sync>;
pub(crate) type Policy = Arc<dyn Fn(&Message) -> Action + Send + Sync>;
pub(crate) type Listeners = Arc<Vec<Arc<Subscription>>>;

pub(crate) struct Subscription {
    id: u64,
    listener: Listener,
    channels: HashSet<Arc<str>>,
}

impl Subscription {
    pub(crate) fn hears(&self, channel: &str) -> bool {
        self.channels.is_empty() || self.channels.contains(channel)
    }
}

pub(crate) enum Entry {
    Message {
        message: Message,
        listeners: Listeners,
    },
    Flush(mpsc::Sender<()>),
}

impl Entry {
    fn deliver(self) {
        match self {
            Entry::Message { message, listeners } => {
                for subscription in listeners.iter().filter(|s| s.hears(&message.channel)) {
                    (subscription.listener)(&message);
                }
            }
            Entry::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

// What listeners log waits apart from the queue, so it keeps its order and never blocks. One queued
// entry and one round of it take turns, so neither side starves the other.
fn run(receiver: &Receiver<Entry>, from_listeners: &Mutex<VecDeque<Entry>>) {
    let deliver_round = || {
        let round = std::mem::take(&mut *from_listeners.lock().unwrap());
        round.into_iter().for_each(Entry::deliver);
    };
    loop {
        let queued = if from_listeners.lock().unwrap().is_empty() {
            let Ok(entry) = receiver.recv() else { break };
            Some(entry)
        } else {
            receiver.try_recv().ok()
        };
        match queued {
            Some(Entry::Flush(done)) => {
                deliver_round();
                let _ = done.send(());
            }
            Some(entry) => {
                entry.deliver();
                deliver_round();
            }
            None => deliver_round(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Core {
    listeners: RwLock<Listeners>,
    listener_count: AtomicUsize,
    has_policy: AtomicBool,
    next_id: AtomicU64,
    policy: RwLock<Option<Policy>>,
    queue: OnceLock<SyncSender<Entry>>,
    from_listeners: Arc<Mutex<VecDeque<Entry>>>,
    worker: Arc<OnceLock<ThreadId>>,
}

impl Core {
    pub(crate) fn in_use(&self) -> bool {
        self.listener_count.load(Ordering::Relaxed) != 0 || self.has_policy.load(Ordering::Relaxed)
    }

    pub(crate) fn listeners(&self) -> Listeners {
        self.listeners.read().unwrap().clone()
    }

    pub(crate) fn policy(&self) -> Option<Policy> {
        if !self.has_policy.load(Ordering::Relaxed) {
            return None;
        }
        self.policy.read().unwrap().clone()
    }

    fn set_listeners(&self, change: impl FnOnce(&mut Vec<Arc<Subscription>>)) {
        let mut listeners = self.listeners.write().unwrap();
        let mut next = listeners.to_vec();
        change(&mut next);
        self.listener_count.store(next.len(), Ordering::Relaxed);
        *listeners = Arc::new(next);
    }

    fn set_policy(&self, policy: Option<Policy>) {
        let mut current = self.policy.write().unwrap();
        self.has_policy.store(policy.is_some(), Ordering::Relaxed);
        *current = policy;
    }

    fn start(&self) -> &SyncSender<Entry> {
        self.queue.get_or_init(|| {
            let (sender, receiver) = mpsc::sync_channel::<Entry>(QUEUE_SIZE);
            let from_listeners = self.from_listeners.clone();
            let worker = self.worker.clone();
            thread::spawn(move || {
                let _ = worker.set(thread::current().id());
                run(&receiver, &from_listeners);
            });
            sender
        })
    }

    fn on_worker(&self) -> bool {
        self.worker.get() == Some(&thread::current().id())
    }

    pub(crate) fn push(&self, entry: Entry) {
        if self.on_worker() {
            self.from_listeners.lock().unwrap().push_back(entry);
        } else {
            let _ = self.start().send(entry);
        }
    }

    pub(crate) fn flush(&self) {
        let Some(queue) = self.queue.get() else {
            return;
        };
        if self.on_worker() {
            return;
        }
        let (done, wait) = mpsc::channel();
        if queue.send(Entry::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }
}

#[derive(Default)]
pub struct Logger {
    channels: RwLock<HashMap<Arc<str>, Arc<Channel>>>,
    core: Arc<Core>,
}

impl Logger {
    pub fn channel(&self, name: &str) -> Arc<Channel> {
        if let Some(channel) = self.channels.read().unwrap().get(name) {
            return channel.clone();
        }
        self.channels
            .write()
            .unwrap()
            .entry(name.into())
            .or_insert_with(|| Arc::new(Channel::new(name, self.core.clone())))
            .clone()
    }

    pub fn listen(
        &self,
        listener: impl Fn(&Message) + Send + Sync + 'static,
        channels: &[&Channel],
    ) -> Listening {
        let subscription = Arc::new(Subscription {
            id: self.core.next_id.fetch_add(1, Ordering::Relaxed),
            listener: Box::new(listener),
            channels: channels
                .iter()
                .map(|channel| channel.name.clone())
                .collect(),
        });
        let id = subscription.id;
        self.core.start();
        self.core.set_listeners(|all| all.push(subscription));
        Listening {
            core: self.core.clone(),
            id,
        }
    }

    pub fn set_policy(&self, policy: impl Fn(&Message) -> Action + Send + Sync + 'static) {
        self.core.set_policy(Some(Arc::new(policy)));
    }

    pub fn clear_policy(&self) {
        self.core.set_policy(None);
    }

    pub fn flush(&self) {
        self.core.flush();
    }
}

pub struct Listening {
    core: Arc<Core>,
    id: u64,
}

impl Listening {
    pub fn remove(&self) {
        self.core
            .set_listeners(|all| all.retain(|s| s.id != self.id));
        self.core.flush();
    }
}

pub(crate) fn respond(action: Action, message: &Message) {
    match action {
        Action::Continue => {}
        Action::Panic => panic!("{}", reason(message)),
        Action::Abort => {
            eprintln!("{}", reason(message));
            std::process::abort()
        }
    }
}

fn reason(message: &Message) -> String {
    format!(
        "logging: {} on channel {}: {}",
        message.severity,
        message.channel,
        message.text()
    )
}
