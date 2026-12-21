# FTP test certificates

These are public test-only fixtures for a local FTPS server. The server key is intentionally included to run isolated integration tests. It is not a production credential.

`ftp-ca.pem` is the test CA certificate; `ftp-server.pem` is valid for `localhost` only. Production code does not trust this CA unless the user explicitly selects its PEM file. No system trust-store changes are made. The CA signing key was removed after generation.
