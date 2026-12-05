import os
import sys
import unittest

sys.path.insert(0, os.environ["PYTHONPATH"])

from focus_history import STACK_LIMIT, History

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


if __name__ == "__main__":
    unittest.main()
