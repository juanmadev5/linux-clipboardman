# Contributing

Thank you for helping! Ideas and bugs go in the
[issues](https://github.com/juanmadev5/linux-clipboardman/issues). For a large change, open
one first so that we can agree on it. Security problems are [reported in private](SECURITY.md).

## Sending a change

1. Fork the repository and create a branch from `dev`.
2. Make the change. The [README](README.md#development) explains where everything is.
3. Run the same checks as the repository:

   ```sh
   cargo fmt
   cargo clippy --all-targets
   cargo test
   ```

4. Open a pull request to `dev`, not to `main`, which only has what is released.

## Guidelines

- One topic for each pull request.
- Add a test when the change can be tested without a desktop.
- Text in the interface goes in `src/i18n.rs`, in English and Spanish.
- Never write what was copied to the terminal or to a file that is not encrypted.
- Explain why a new dependency is needed.

## Releasing

For maintainers. All the work happens in `dev`; what reaches `main` is published.

1. In `dev`, raise `version` in `Cargo.toml` and run `cargo check` to update `Cargo.lock`.
2. Open a pull request from `dev` to `main`. It builds the packages and tries to install them.
3. Merge it with a merge commit, not a squash: the release notes list the commits.

The [release workflow](.github/workflows/release.yml) then creates the tag and the release
with the `.deb`, `.rpm` and `.tar.xz` for x86_64 and arm64. If the version already has a
release, it publishes nothing.

## License

Contributions are published under the [MIT license](LICENSE), like the rest of the project.
You keep the copyright of what you write.
