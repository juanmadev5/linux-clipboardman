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

## License

Contributions are published under the [GPL, version 3 or later](LICENSE), like the rest of
the project. You keep the copyright of what you write.
