import os
import sys
import unittest

sys.path.insert(0, os.environ["PYTHONPATH"])

from focus_history import EXPECTED_EVENT_TTL_SECONDS, STACK_LIMIT, History

EVERYTHING_ALIVE = lambda pane_id: True


def visited(*panes):
    history = History()
    for pane in panes:
        history.visit(pane)
    return history


class HistoryTest(unittest.TestCase):
    def test_back_and_forward_walk_the_visit_order(self):
        history = visited("a", "b", "c")
        self.assertEqual(history.step(-1, EVERYTHING_ALIVE), "b")
        self.assertEqual(history.step(-1, EVERYTHING_ALIVE), "a")
        self.assertEqual(history.step(1, EVERYTHING_ALIVE), "b")

    def test_stepping_past_either_end_returns_nothing_and_keeps_position(self):
        history = visited("a", "b")
        self.assertIsNone(history.step(1, EVERYTHING_ALIVE))
        history.step(-1, EVERYTHING_ALIVE)
        self.assertIsNone(history.step(-1, EVERYTHING_ALIVE))
        self.assertEqual(history.index, 0)

    def test_focus_event_caused_by_stepping_is_not_pushed(self):
        history = visited("a", "b", "c")
        target = history.step(-1, EVERYTHING_ALIVE)
        history.visit(target)
        self.assertEqual(history.stack, ["a", "b", "c"])
        self.assertEqual(history.step(1, EVERYTHING_ALIVE), "c")

    def test_new_focus_after_back_drops_the_forward_entries(self):
        history = visited("a", "b", "c")
        history.step(-1, EVERYTHING_ALIVE)
        history.visit("d")
        self.assertEqual(history.stack, ["a", "b", "d"])
        self.assertIsNone(history.step(1, EVERYTHING_ALIVE))

    def test_refocusing_the_current_pane_is_not_pushed(self):
        history = visited("a", "a", "b", "b")
        self.assertEqual(history.stack, ["a", "b"])

    def test_closed_panes_are_skipped(self):
        history = visited("a", "b", "c")
        self.assertEqual(history.step(-1, lambda pane_id: pane_id != "b"), "a")

    def test_only_closed_panes_ahead_returns_nothing(self):
        history = visited("a", "b")
        self.assertIsNone(history.step(-1, lambda pane_id: False))
        self.assertEqual(history.index, 1)

    def test_oldest_entries_are_dropped_past_the_limit(self):
        history = visited(*[str(i) for i in range(STACK_LIMIT + 5)])
        self.assertEqual(len(history.stack), STACK_LIMIT)
        self.assertEqual(history.stack[history.index], str(STACK_LIMIT + 4))

    def test_state_roundtrips_through_json_form(self):
        history = visited("a", "b", "c")
        history.step(-1, EVERYTHING_ALIVE)
        restored = History(**history.to_dict())
        self.assertEqual(restored.step(1, EVERYTHING_ALIVE), "c")

    def test_expected_events_are_consumed_after_the_stack_moved_on(self):
        history = visited("a", "b", "c")
        history.expect(history.step(-1, EVERYTHING_ALIVE))
        history.expect(history.step(1, EVERYTHING_ALIVE))
        history.visit("b")
        history.visit("c")
        self.assertEqual(history.stack, ["a", "b", "c"])
        self.assertEqual(history.index, 2)
        self.assertEqual(history.expected, [])

    def test_expired_expectation_does_not_swallow_a_real_focus_change(self):
        now = [1000.0]
        history = History(stack=["a", "b", "c"], index=2, clock=lambda: now[0])
        history.expect(history.step(-1, EVERYTHING_ALIVE))
        now[0] += EXPECTED_EVENT_TTL_SECONDS + 1
        history.visit("a")
        self.assertEqual(history.stack, ["a", "b", "a"])

    def test_expectation_left_by_a_move_to_the_focused_pane_expires_because_herdr_emits_no_event_for_it(self):
        now = [1000.0]
        history = History(stack=["a", "b", "c"], index=2, clock=lambda: now[0])
        history.expect("b")
        now[0] += EXPECTED_EVENT_TTL_SECONDS + 1
        history.visit("b")
        self.assertEqual(history.stack, ["a", "b", "c", "b"])

    def test_expectation_survives_the_json_roundtrip(self):
        history = visited("a", "b")
        history.expect("a")
        restored = History(**history.to_dict())
        restored.visit("a")
        self.assertEqual(restored.stack, ["a", "b"])


if __name__ == "__main__":
    unittest.main()
