# Rules for AI agents used to contribute to eafrei

1. Follow CONTRIBUTING.md file from the repo.
2. Comments in the code should be short and easy to understand
3. You MUST NOT USE CODE BASED ON THESE LICENSES: MPL 2.0, GPL, AGPL, LGPL.
4. Check if somebody is already doing what you want to do.
5. Ask the user before:
    - doing `git push`, `git push --force`, `git commit`
    - removing branches from the repo
    - publishing new versions
6. You MUST NOT use empty/dummy functions
7. Do not use `.unwrap()` or `panic!` in the production code.
8. Run `cargo check` and `cargo test` before finishing. Do not delete or ignore failing tests.
9. Do what the user wants you to do, do not do anything more.
10. If the user asks you to implement security patches, implement the patches only. Check the web and the code before implementing any missing patches.
11. Do not commit agent-specific folders or scratch files (e.g., `.cursor/`, `.claude/`, `.gemini/`, `.aider*`).
