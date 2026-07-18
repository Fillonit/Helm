import { useState, type FormEvent } from "react";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";
import { Dialog, TextField } from "./ui/Dialog";
import { useWorkspaces } from "../stores/workspaces";

/** Create a project from a local git repo path, name, and base branch. */
export function AddProjectDialog({
  onClose,
}: {
  onClose: () => void;
}): JSX.Element {
  const addProject = useWorkspaces((s) => s.addProject);
  const [repoPath, setRepoPath] = useState("");
  const [name, setName] = useState("");
  const [baseBranch, setBaseBranch] = useState("main");
  const [setupScript, setSetupScript] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      await addProject({
        name: name.trim(),
        repo_path: repoPath.trim(),
        base_branch: baseBranch.trim(),
        ...(setupScript.trim() ? { setup_script: setupScript.trim() } : {}),
      });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setSubmitting(false);
    }
  };

  const canSubmit =
    repoPath.trim() !== "" && name.trim() !== "" && baseBranch.trim() !== "";

  return (
    <Dialog title="Add project" onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-3">
        <TextField
          label="Repository path"
          placeholder="/Users/you/code/my-repo"
          value={repoPath}
          onChange={(e) => setRepoPath(e.target.value)}
        />
        <TextField
          label="Name"
          placeholder="my-repo"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <TextField
          label="Base branch"
          value={baseBranch}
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
          <Button
            type="submit"
            variant="primary"
            disabled={!canSubmit || submitting}
          >
            {submitting ? <Spinner size={14} /> : null}
            Add project
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
