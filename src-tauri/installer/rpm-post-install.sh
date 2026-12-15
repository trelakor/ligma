# Chromium's sandbox helper, which it uses where it can't sandbox through
# user namespaces, must be setuid root
chmod 4755 /usr/lib/Ligma/electron/chrome-sandbox
