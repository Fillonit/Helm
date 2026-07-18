import { useState, type FormEvent } from "react";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";
import { Dialog, TextField } from "./ui/Dialog";
import { useWorkspaces } from "../stores/workspaces";

/** Create a worktree workspace (name only) under a project, then select it. */
export function NewWorkspaceDialog({
  projectId,
  onClose,
}: {
  projectId: number;
  onClose: () => void;
}): JSX.Element {
  const addWorkspace = useWorkspaces((s) => s.addWorkspace);
  const [name, setName] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [nameError, setNameError] = useState<string | undefined>(undefined);

  const submit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    if (name.trim() === "") {
      setNameError("Required");
      return;
    }
    setNameError(undefined);
    setError(null);
    setSubmitting(true);
    try {
      await addWorkspace(projectId, name.trim());
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setSubmitting(false);
    }
  };

  return (
    <Dialog title="New workspace" onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-3">
        <TextField
          label="Name"
          placeholder="fix-login-bug"
          value={name}
          error={nameError}
          onChange={(e) => setName(e.target.value)}
        />
        {error ? (
          <p className="text-[12px] text-[var(--status-error)]">{error}</p>
        ) : null}
        <div className="mt-1 flex items-center justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={submitting}>
            {submitting ? <Spinner size={14} /> : null}
            Create
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
