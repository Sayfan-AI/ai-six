import os

from ai_six.object_model import Tool, Parameter
from ai_six.tools.base.output import resolve_path, to_bool


class EditFile(Tool):
    """Exact-string replacement: models edit far more reliably this way than with sed or patch."""

    def __init__(self, cwd: str | None = None):
        self.cwd = cwd or os.getcwd()
        super().__init__(
            name='edit_file',
            description=(
                "Edit a file by replacing an exact string. old_string must match the file exactly, "
                "including whitespace and indentation, and must occur once unless replace_all is "
                "true; include surrounding lines to make it unique. Read the file first. Relative "
                f"paths are resolved against {self.cwd}."
            ),
            parameters=[
                Parameter(name='path', type='string', description='Path of the file to edit'),
                Parameter(name='old_string', type='string', description='Exact text to replace'),
                Parameter(name='new_string', type='string', description='Replacement text'),
                Parameter(name='replace_all', type='boolean', description='Replace every occurrence (default false)'),
            ],
            required={'path', 'old_string', 'new_string'},
        )

    def run(self, path: str, old_string: str, new_string: str, replace_all=False, **kwargs) -> str:
        full_path = resolve_path(self.cwd, path)
        replace_all = to_bool(replace_all, 'replace_all')
        if not old_string:
            raise ValueError('old_string must not be empty; use write_file to create or overwrite a file')
        if old_string == new_string:
            raise ValueError('old_string and new_string are identical; nothing to change')
        # newline='' keeps line endings exactly as they are in the file
        with open(full_path, encoding='utf-8', newline='') as f:
            text = f.read()
        count = text.count(old_string)
        if count == 0:
            raise ValueError(f'old_string not found in {full_path}; it must match exactly, '
                             'including whitespace and indentation')
        if count > 1 and not replace_all:
            raise ValueError(f'old_string occurs {count} times in {full_path}; include more surrounding '
                             'context to make it unique, or set replace_all to true')
        replaced = count if replace_all else 1
        updated = text.replace(old_string, new_string, -1 if replace_all else 1)
        with open(full_path, 'w', encoding='utf-8', newline='') as f:
            f.write(updated)
        return f"Replaced {replaced} occurrence{'' if replaced == 1 else 's'} in {full_path}"
