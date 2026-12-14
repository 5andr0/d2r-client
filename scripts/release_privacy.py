"""Check release executable bytes for home paths and private IP literals.

Scan the whole file, including debug records and unaligned strings. This checks
literal UTF-8 and UTF-16LE text only. It neither validates PE structure nor
looks for machine-specific names, encoded data or dynamically built strings.
"""
import ipaddress
import re


class PrivacyError(ValueError):
    """Safe to report in build logs. Never include a path or matched bytes."""


_PROGRAMS = ("d2r-client.exe", "d2r-realm.exe", "dxbc-shader-translator.exe", "d2-server.exe", "d2-gateway.exe")
_FOLD = bytes.maketrans(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ\\", b"abcdefghijklmnopqrstuvwxyz/")
_HOME = re.compile(r"/(home|users)/+([^/\x00-\x1f<>:{}%*?\"|\ufffd]+)(?=/|\0|$)")
_V4 = re.compile(r"[0-9]{1,3}(?:\.[0-9]{1,3}){3}(?![0-9]|\.[0-9])")
_V6 = re.compile(r"f[cd][0-9a-f]{2}:[0-9a-f:]+")
# is_private also includes loopback, documentation addresses and other
# non-global space. Use only RFC 1918 and IPv6 unique local addresses.
_PRIVATE = tuple(map(ipaddress.ip_network, ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7")))


def _candidates(data, prefixes, size):
    # Search literal bytes first. Decode only bounded windows, starting at
    # the match so an unrelated byte cannot shift UTF-16 alignment.
    for encoding, width in (("utf-8", 1), ("utf-16le", 2)):
        for prefix in prefixes:
            for match in re.finditer(re.escape(prefix.encode(encoding)), data):
                start = match.start()
                before = data[max(0, start - 2 * width):start].decode(encoding, "replace")
                text = data[start:start + size * width].decode(encoding, "replace")
                yield before, text


def _home(text):
    # Library fragments and templates such as "/home/" or "Users/<user>"
    # lack a concrete profile. Shared Windows profiles are system locations.
    match = _HOME.match(text)
    if not match or match[2].strip() in ("", ".", ".."):
        return False
    return match[1] != "users" or match[2] not in ("public", "default", "default user", "all users")


def _endpoint(before, text):
    if text.startswith("f"):
        if re.search(r"[0-9a-f:]$", before):
            return False  # another address may contain an fcxx/fdxx group
        match = _V6.match(text)
    else:
        # Don't extract a subnet from the middle of a longer dotted version.
        if re.search(r"[0-9]\.?$", before):
            return False
        match = _V4.match(text)
    if not match:
        return False
    try:
        address = ipaddress.ip_address(match[0])
    except ValueError:
        return False
    return any(address in network for network in _PRIVATE)


def check_binary(name: str, data: bytes) -> None:
    """Raise PrivacyError with occurrence counts, or return None on success."""
    folded = data.translate(_FOLD)
    homes = sum(_home(text) for _, text in _candidates(folded, ("/home/", "/users/"), 512))
    endpoints = sum(_endpoint(before, text) for before, text in
                    _candidates(folded, ("10.", "172.", "192.168.", "fc", "fd"), 48))
    if homes or endpoints:
        label = name if name in _PROGRAMS else "binary"
        raise PrivacyError(f"{label}: home-path={homes}, private-endpoint={endpoints}")
