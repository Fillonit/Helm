import { LoaderCircle } from "lucide-react";

export function Spinner({ size = 14 }: { size?: number }): JSX.Element {
  return (
    <LoaderCircle
      size={size}
      className="animate-spin text-ink-3"
      aria-label="Loading"
    />
  );
}
