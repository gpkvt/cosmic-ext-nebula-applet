# AI usage

## Development assistance

COSMIC Nebula Applet is maintained by gpkvt with AI-assisted development. OpenAI ChatGPT has been used to investigate protocols, propose and implement changes, review code, prepare tests, write documentation and assist with GitHub maintenance.

AI assistance does not mean that generated code is correct, secure, hardware-tested or independently reviewed. The maintainer decides which changes are accepted. Contributors remain responsible for their submissions regardless of how they were produced.

## Contribution guidelines

AI-assisted contributions are welcome under the same standards as other contributions:

- Follow [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md). Prefer simple, maintainable implementations and avoid unnecessary dependencies.
- Verify API names, protocol details, dependency requirements and other factual claims against reliable sources. Do not invent vendor commands or capabilities.
- Review generated changes, add relevant regression tests and report the checks actually run. Never claim successful compilation, CI or hardware verification without evidence.
- Preserve third-party attribution and licensing. Do not submit generated or copied material whose license is incompatible with the project.
- Do not provide AI tools with pairing PINs, private keys, credentials, personal call information or unredacted diagnostics.
- Disclose substantial AI assistance in the pull request, including the tool used, what it helped with and the verification performed.

AI agents working in the repository must follow its instructions, use focused branches and pull requests, and avoid unauthorized upstream changes, live-device operations or destructive actions.

## Runtime behavior

The applet itself does not use AI models, cloud inference, analytics or AI services. AI assistance is part of development, not a runtime dependency. Normal projector control and optional call handling remain local.

See [SECURITY.md](SECURITY.md) for security reporting and [AUTHORS.md](AUTHORS.md) for attribution.
