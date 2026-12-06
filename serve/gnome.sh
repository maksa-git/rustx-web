#!/usr/bin/env bash
curl -fsSL "${SERVER_URL:-http://192.168.1.41:8000}/setup.sh" | bash -s -- gnome
