from unittest.mock import MagicMock, patch

from ai_six.agent import tool_manager
from ai_six.tools.base.a2a_tool import A2ATool

TASK_TOOLS = {"a2a_list_tasks", "a2a_cancel_task", "a2a_send_message", "a2a_task_status"}


def configure(**filters):
    skill = MagicMock(spec=A2ATool)
    with patch.object(tool_manager.A2AManager, "initialize"), \
            patch.object(tool_manager.A2AManager, "configure_message_pump"):
        tools = tool_manager.configure_a2a_integration(
            {"srv_skill": skill}, "/tmp/mem", "sid", lambda m: None, **filters)
    return set(tools) - {"srv_skill"}


def test_all_task_tools_added_without_filters():
    assert configure() == TASK_TOOLS


def test_enabled_tools_limit_task_tools():
    assert configure(enabled_tools=["srv_skill", "a2a_task_status"]) == {"a2a_task_status"}


def test_disabled_tools_remove_task_tools():
    assert configure(disabled_tools=["a2a_cancel_task"]) == TASK_TOOLS - {"a2a_cancel_task"}
