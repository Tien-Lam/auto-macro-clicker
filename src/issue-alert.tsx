/** The current problem in full. The status bar only says that there is one. */
export function IssueAlert({ issue }: { issue: string | null }) {
  if (!issue) return null;
  return (
    <div className="status-alert" role="alert" aria-live="assertive">
      <strong>Issue:</strong>
      {" "}
      <span>{issue}</span>
    </div>
  );
}
