## eafrei Contributing Guide

### 1. Most important

- Rust only - you can't use C++, C#, etc.
- Test before you commit - broken code won't be passed through a PR
- Commit messages must briefly explain what you changed (if you are committing a security patch, just use `"Security patches"` and describe what you changed).
- The code is licensed under the MIT or Apache 2.0 license.

### 2. Tips

- AI is allowed, but you must describe how it works, what it does, and what it displays (if applicable). You can use AI agents like Antigravity, Codex, or Claude Code, or Aider for local AI models.
- Taking inspiration from other web servers is allowed. Do not copy code 1:1 if you aren't the owner of the code, especially if it's licensed under GPL, AGPL, or LGPL!
- Code comments are allowed, but not required.
- Run `cargo check` and `cargo test` before compiling.

### 3. File hierarchy

- `/src` - main source code of eafrei
- `/public` - default `.htaccess` and HTML files location
- `/config` - configuration files
- `/packaging` - files for building `deb` and `rpm` packages
