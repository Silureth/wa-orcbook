# Security policy

## Reporting a vulnerability

Please report security problems **privately**, through GitHub's
[private vulnerability reporting](https://github.com/Silureth/wa-orcbook/security/advisories/new)
(the "Report a vulnerability" button on the repository's Security tab),
not in a public issue.

Include what you found, how to reproduce it (for example a crafted save
game or data file), and which version you used (`orcbook --version`, or
the launcher's title). Reports are answered as soon as possible.

## What counts

orcbook reads files: the game's data, save games, `orcbook.ini` and
override packs. A file that makes it crash is a bug; one that makes it
run code, or read or write files outside the game folder and its save
directory, is a security problem. Problems in the downloads themselves
(for example a release file that doesn't match its attestation or
checksum) count too.

## Supported versions

Fixes go into the latest release. The downloads come with SHA-256
checksums, build provenance attestations and VirusTotal scans; see
"Verifying the downloads" in each release's notes.
