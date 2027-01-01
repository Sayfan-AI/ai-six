"""Helpers shared by the bash and file tools (kept in sync with the Rust version in rs/src/tools)."""
import os

# Per-stream output limit for tool results sent back to the model
MAX_OUTPUT_BYTES = 30_000


def truncate_middle(data: bytes, limit: int = MAX_OUTPUT_BYTES) -> str:
    """Keep the head and tail of oversized output, noting how much was cut from the middle."""
    if len(data) <= limit:
        return data.decode(errors='replace')
    half = limit // 2
    return (f"{data[:half].decode(errors='replace')}\n"
            f"... [{len(data) - 2 * half} bytes truncated] ...\n"
            f"{data[-half:].decode(errors='replace')}")


def resolve_path(cwd: str, path: str) -> str:
    """Resolve relative paths against the tool's working directory."""
    return path if os.path.isabs(path) else os.path.join(cwd, path)


def to_int(value, name: str) -> int | None:
    """Models sometimes send numbers as strings, so accept both."""
    if value is None or (isinstance(value, str) and not value.strip()):
        return None
    try:
        result = int(value)
    except (TypeError, ValueError):
        raise ValueError(f"argument '{name}' must be a non-negative integer")
    if result < 0:
        raise ValueError(f"argument '{name}' must be a non-negative integer")
    return result


def to_bool(value, name: str) -> bool:
    if value is None or isinstance(value, bool):
        return bool(value)
    if isinstance(value, str) and value.strip().lower() in ('true', 'false', ''):
        return value.strip().lower() == 'true'
    raise ValueError(f"argument '{name}' must be a boolean")
