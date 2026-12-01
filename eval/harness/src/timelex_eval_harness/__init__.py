"""Gate A evaluation harness for TimeLex."""

from timelex_eval_harness.gates import (
    GateCheckResult,
    GateEvaluationResult,
    GateThresholds,
    evaluate_gates,
)
from timelex_eval_harness.pipeline import (
    EvaluationMetrics,
    EvaluationReport,
    run_evaluation,
)

__all__ = [
    "EvaluationMetrics",
    "EvaluationReport",
    "GateCheckResult",
    "GateEvaluationResult",
    "GateThresholds",
    "evaluate_gates",
    "run_evaluation",
]
