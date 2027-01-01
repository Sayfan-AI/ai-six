from unittest.mock import patch

import pytest

from frontend.cli import ai6


@pytest.mark.parametrize("error", [EOFError, KeyboardInterrupt])
def test_end_of_input_ends_the_chat(error):
    with patch("builtins.input", side_effect=error):
        assert ai6.get_user_input() is None


def test_exit_and_blank_lines():
    with patch("builtins.input", side_effect=["", "  ", "hello"]):
        assert ai6.get_user_input() == "hello"
    with patch("builtins.input", side_effect=[" EXIT "]):
        assert ai6.get_user_input() is None
