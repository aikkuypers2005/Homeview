#!/bin/sh
# Enable SSH only when the owner has placed a public key file on the
# Windows-readable config partition (authorized_keys or authorized_keys.txt).
# Generates and keeps SSH host keys on the persistent data partition (/run/rugix/state/ssh).
set -eu

config_dir="/run/rugix/mounts/config"
key_src=""
for candidate in "$config_dir/authorized_keys" "$config_dir/authorized_keys.txt"; do
    if [ -f "$candidate" ]; then
        key_src="$candidate"
        break
    fi
done

[ -n "$key_src" ] || exit 0

tmp_keys="$(mktemp /run/homeos-ssh-keys.XXXXXX)"
trap 'rm -f "$tmp_keys"' EXIT

# Accept standard OpenSSH public key lines and strip Windows CR characters.
tr -d '\r' < "$key_src" | grep -E '^(ssh-(ed25519|rsa|dss)|ecdsa-sha2-nistp(256|384|521)|sk-(ssh-ed25519|ecdsa-sha2-nistp256)@openssh\.com) ' > "$tmp_keys" || true

if [ ! -s "$tmp_keys" ]; then
    exit 0
fi

ssh_state_dir="/run/rugix/state/ssh"
install -d -m 0700 -o root -g root "$ssh_state_dir"
if [ ! -f "$ssh_state_dir/ssh_host_ed25519_key" ]; then
    ssh-keygen -q -t ed25519 -N "" -f "$ssh_state_dir/ssh_host_ed25519_key"
fi
if [ ! -f "$ssh_state_dir/ssh_host_rsa_key" ]; then
    ssh-keygen -q -t rsa -b 3072 -N "" -f "$ssh_state_dir/ssh_host_rsa_key"
fi

install -d -m 0700 -o root -g root /run/homeos-ssh
install -m 0600 -o root -g root "$tmp_keys" /run/homeos-ssh/authorized_keys
systemctl start --no-block ssh.service
