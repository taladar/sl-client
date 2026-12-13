# sl-e2e-macros

The `#[stage_test]` attribute of the end-to-end stage (`sl-e2e`, which
re-exports it as `sl_e2e::stage_test`). It turns one test function into one
nextest test per backend, `<test>::in_process` and `<test>::process`, and with
`#[stage_test(each_fake_flavour)]` into one per fake-grid flavour and backend,
`<test>::second_life::process` and so on. Each runs the function with its
backend pinned, so the runs of a long stage spread over the end-to-end group's
threads, and a failure names the backend and flavour it failed on.
