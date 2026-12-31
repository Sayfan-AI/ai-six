import unittest

from ai_six.llm_providers.openai_provider import OpenAIProvider
from ai_six.object_model import AssistantMessage, ToolCall, ToolMessage, Usage, UserMessage


class TestOpenAIMessageFormat(unittest.TestCase):
    """Replayed history must be valid for strict OpenAI-compatible APIs (e.g. FreeAI)."""

    def test_assistant_without_tool_calls_omits_null_fields(self):
        msg = AssistantMessage(content="hi", usage=Usage(input_tokens=1, output_tokens=2))
        self.assertEqual(OpenAIProvider._message2dict(msg), {"content": "hi", "role": "assistant"})

    def test_assistant_with_tool_calls(self):
        tc = ToolCall(id="call_1", name="ls", arguments="{}", required=[])
        msg = AssistantMessage(content=None, tool_calls=[tc])
        self.assertEqual(OpenAIProvider._message2dict(msg), {
            "role": "assistant",
            "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "ls", "arguments": "{}"}}],
        })

    def test_user_and_tool_messages(self):
        self.assertEqual(OpenAIProvider._message2dict(UserMessage(content="q")), {"content": "q", "role": "user"})
        msg = ToolMessage(content="out", name="ls", tool_call_id="call_1")
        self.assertEqual(OpenAIProvider._message2dict(msg),
                         {"content": "out", "name": "ls", "tool_call_id": "call_1", "role": "tool"})


if __name__ == "__main__":
    unittest.main()
