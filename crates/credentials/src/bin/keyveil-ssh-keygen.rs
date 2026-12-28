//! Git passes a file for signing. Only the desktop process opens that file.
//! The protected service receives bytes and the name of a registered key.
use keyveil_credentials::{
    managed::{self, DENIED, Progress, ssh::Operation},
    signing::{self, SigningDisplay},
};
use keyveil_overlay::CredentialOperation;
use std::{
    env,
    fs::File,
    io::{self, Seek},
    os::{
        fd::AsFd,
        unix::{fs::OpenOptionsExt, process::CommandExt},
    },
    path::PathBuf,
    process::{Command, ExitCode},
};

fn signing(args: &[String]) -> io::Result<(Operation, Option<PathBuf>)> {
    match args {
        [flag, option, key] if flag == "-y" && option == "-f" => {
            Ok((Operation::Public { key: key.clone() }, None))
        }
        [mode, action, n, namespace, f, key, rest @ ..]
            if mode == "-Y" && action == "sign" && n == "-n" && namespace == "git" && f == "-f" =>
        {
            let path = match rest {
                [] => None,
                [path] if path == "-" => None,
                [path] if !path.starts_with('-') => Some(PathBuf::from(path)),
                _ => return Err(DENIED.into()),
            };
            Ok((Operation::Sign { key: key.clone() }, path))
        }
        _ => Err(DENIED.into()),
    }
}

fn run() -> io::Result<u8> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if signing::run_display(&args, CredentialOperation::SshSign) {
        return Ok(0);
    }
    let args = args
        .into_iter()
        .map(|s| s.into_string().map_err(|_| DENIED))
        .collect::<Result<Vec<_>, _>>()?;
    if matches!(args.as_slice(),[flag,action,..] if flag=="-Y" && matches!(action.as_str(),"verify"|"find-principals"|"match-principals"|"check-novalidate"))
    {
        return Err(Command::new("ssh-keygen").args(args).exec());
    }
    let (op, path) = signing(&args)?;
    let sign = matches!(op, Operation::Sign { .. });
    let mut panel = SigningDisplay::default();
    let input = match &path {
        None => io::stdin().as_fd().try_clone_to_owned()?,
        Some(path) => File::open(path)?.into(),
    };
    let output = path.map(|p| p.with_added_extension("sig"));
    let fd = match &output {
        None => io::stdout().as_fd().try_clone_to_owned()?,
        Some(path) => {
            if path.try_exists()? {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            rustix::fs::memfd_create(c"signature", rustix::fs::MemfdFlags::CLOEXEC)?
        }
    };
    let result = managed::Operation::Ssh(op).run(&input, &fd, |progress| {
        if sign && matches!(progress, Progress::Touch) {
            panel.touch();
            Ok(())
        } else {
            Err(DENIED.into())
        }
    });
    if matches!(result, Ok(0)) && sign {
        // Only publish a completed signature. Never replace or unlink an
        // existing file, including one created while the dialog was open.
        if let Some(path) = output {
            let mut signed = File::from(fd);
            signed.rewind()?;
            let mut destination = File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
            io::copy(&mut signed, &mut destination)?;
        }
        panel.complete();
    }
    result
}

fn main() -> ExitCode {
    run().map(ExitCode::from).unwrap_or(ExitCode::FAILURE)
}

#[test]
fn only_git_signatures_and_managed_public_keys_are_requested() {
    let parse = |s: &str| signing(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
    assert!(parse("-Y sign -n git -f main").is_ok());
    assert_eq!(
        parse("-Y sign -n git -f main payload").unwrap().1.unwrap(),
        PathBuf::from("payload")
    );
    assert!(parse("-Y sign -n other -f main").is_err());
    assert!(parse("-Y sign -n git -f main -P").is_err());
    assert!(parse("-y -f main").is_ok());
}
