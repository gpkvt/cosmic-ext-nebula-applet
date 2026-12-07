# Vendored Android TV Remote v2 module

Source: https://github.com/pronkproject/chromiacast/tree/65a398c7fe1b0b65c5fe9e3455f047eae5b50631

Only the Android TV protocol module and its TLS helper are included, under the original MIT license. The separate manifest allows the current libcosmic dependency graph to use a newer compatible `time` release instead of upstream's exact MSRV-driven pin. No upstream repository is modified. Review this snapshot and upstream fixes when updating dependencies. The upstream protocol source and tests are preserved with local changes for optional exact server-certificate pinning after PIN pairing. Pairing and legacy unpinned control accept self-signed certificates; use only on a trusted LAN.
