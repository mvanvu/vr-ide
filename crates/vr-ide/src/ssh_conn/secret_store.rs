//! The secret store backends: Secret Service and the login session keyring (filled by a later task).

// Linked now so the pinned versions are part of the lock file; the backends use them next.
use dbus_secret_service as _;
use linux_keyutils as _;
