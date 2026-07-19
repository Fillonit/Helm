import { useState, type FormEvent } from "react";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";
import { Dialog, TextField } from "./ui/Dialog";
import { useWorkspaces } from "../stores/workspaces";
import type { Project } from "../lib/protocol";

/**
 * Edit a project's name, base branch, and setup script. The repository path is
 * immutable (existing worktrees derive from it), so it's shown read-only.
 */
export function EditProjectDialog({
  project,
  onClose,
}: {
  project: Project;
  onClose: () => void;
}): JSX.Element {
  const editProject = useWorkspaces((s) => s.editProject);
  const [name, setName] = useState(project.name);
  const [baseBranch, setBaseBranch] = useState(project.base_branch);
  const [setupScript, setSetupScript] = useState(project.setup_script ?? "");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [fieldErrors, setFieldErrors] = useState<{
    name?: string;
    baseBranch?: string;
  }>({});

  const submit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    const errors: typeof fieldErrors = {};
    if (name.trim() === "") errors.name = "Required";
    if (baseBranch.trim() === "") errors.baseBranch = "Required";
    setFieldErrors(errors);
    if (Object.keys(errors).length > 0) return;
    setError(null);
    setSubmitting(true);
    try {
      await editProject(project.id, {
        name: name.trim(),
        base_branch: baseBranch.trim(),
        ...(setupScript.trim() ? { setup_script: setupScript.trim() } : {}),
      });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setSubmitting(false);
    }
  };

  return (
    <Dialog title="Edit project" onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-3">
        <div className="flex flex-col gap-1.5">
          <span className="text-[11px] font-medium text-ink-2">
            Repository path
          </span>
          <span className="truncate rounded-[var(--r)] border border-line-subtle bg-panel px-2.5 py-1.5 font-mono text-[12px] text-ink-3">
            {project.repo_path}
          </span>
        </div>
        <TextField
          label="Name"
          value={name}
          error={fieldErrors.name}
          onChange={(e) => setName(e.target.value)}
        />
        <TextField
          label="Base branch"
          value={baseBranch}
          error={fieldErrors.baseBranch}
          onChange={(e) => setBaseBranch(e.target.value)}
        />
        <TextField
          label="Setup script (optional)"
          placeholder="pnpm install"
          value={setupScript}
          onChange={(e) => setSetupScript(e.target.value)}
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
            Save changes
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
