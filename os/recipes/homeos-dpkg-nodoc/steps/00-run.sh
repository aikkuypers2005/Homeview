#!/bin/bash
# Configure dpkg before core recipes unpack kernels, firmware, or packages so
# manuals, docs, and extra locales are never written to the read-only system.
set -euo pipefail

mkdir -p "${RUGIX_ROOT_DIR}/etc/dpkg/dpkg.cfg.d"
cat > "${RUGIX_ROOT_DIR}/etc/dpkg/dpkg.cfg.d/01-nodoc" <<'EOF'
path-exclude=/usr/share/doc/*
path-include=/usr/share/doc/*/copyright
path-exclude=/usr/share/man/*
path-exclude=/usr/share/info/*
path-exclude=/usr/share/groff/*
path-exclude=/usr/share/lintian/*
path-exclude=/usr/share/linda/*
path-exclude=/usr/share/locale/*
path-include=/usr/share/locale/locale.alias
EOF
