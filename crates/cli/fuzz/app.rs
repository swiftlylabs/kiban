use kiban_cli::{App, Command, Flag, Invocation, choices, flags};

choices! {
    pub enum Format {
        Text = "text",
        Json = "json",
    }
}

flags! {
    pub struct Global {
        verbose: bool = Flag::switch().short('v'),
        token: Option<String> = Flag::optional().short('é'),
    }
}

flags! {
    pub struct Options {
        steps: u32 = Flag::new(1).short('s'),
        dry_run: bool = Flag::switch().short('n'),
        format: Format = Flag::new(Format::Text).choices(Format::CHOICES),
        host: Option<String> = Flag::optional().short('h'),
    }
}

flags! {
    pub struct Greet {
        greeting: String = Flag::required().help("what to say"),
    }
}

pub fn app() -> App<Global> {
    let migrate = Command::new("migrate")
        .args("[table]", ..=1)
        .complete_args(|_, _| vec!["users".into(), "order items".into()])
        .run(|_: &mut Invocation<Global>, _: Options| Ok(()));
    let greet = Command::new("greet")
        .args("<name>...", 1..)
        .run(|_, _: Greet| Ok(()));
    App::new(
        Command::new("myapp")
            .command(Command::new("db").command(migrate))
            .command(greet),
    )
    .version("1.0.0")
}
