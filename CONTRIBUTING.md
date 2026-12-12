# Contributing to LARP DualSense

Keep each pull request focused on one controller feature, fix, or documentation update. Search this fork's open issues and pull requests for related work before opening a new one. [LARP DualSense issues](https://github.com/iPrintScreen/larp-duelsense/issues) · [LARP DualSense pull requests](https://github.com/iPrintScreen/larp-duelsense/pulls)

Add regression coverage for changes to input, haptics, speaker routing, trigger effects, or the driving notch. Run the suites that cover the changed code:

```powershell
cargo test --locked -p larp-hle
cargo test --locked -p larp-loader
```

Report the exact checks you ran and any failures. For gameplay results, include the controller model, connection type, backend, GPU, title build, and steps you tested. Keep builds, logs, and game assets out of commits. See [repository guidance](AGENTS.md) for inherited runtime constraints.
