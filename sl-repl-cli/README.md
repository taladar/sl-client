# sl-repl-cli

The runtime-independent half of the two REPL binaries,
[`sl-repl-tokio`](../sl-repl-tokio) and [`sl-repl-bevy`](../sl-repl-bevy).

The two binaries differ only in the runtime that carries a session: a tokio
`Client` with its channels, or a Bevy `SlClientPlugin` with its messages.
Everything around that lives here once, so the two cannot drift apart:

- the command line (`Options`, `RunArgs`, `Subcommand`) and the packaging
  sub-commands, under each binary's own name;
- the login-URI ladder (`--login-uri`, `--grid`, the avatar's own, the local
  default) and the `--http-proxy` option;
- the logging (an always-on trace file plus a terminal layer that never
  corrupts the interactive prompt);
- the input (the line editor thread, or a replayed script or stdin);
- the `ReplDriver`, the loop body both runtimes run: it folds events,
  diagnostics and capabilities into the placeholder context, fires the smoke
  battery, holds input lines back while a `script` verb runs, and logs out once
  the input has ended. A runtime hands it a closure that sends a command.

It builds on [`sl-repl`](../sl-repl), the sans-I/O command grammar, registry
and formatters, and does no networking of its own.
