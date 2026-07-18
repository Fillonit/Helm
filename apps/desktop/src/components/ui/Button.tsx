import type { ButtonHTMLAttributes } from "react";

type Props = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "ghost" | "danger";
  size?: "sm" | "md";
};

const base =
  "inline-flex items-center gap-1.5 rounded-md font-medium transition-colors duration-150 cursor-pointer disabled:opacity-40 disabled:cursor-default select-none";
const variants = {
  primary:
    "bg-accent text-accent-contrast hover:bg-accent-hover active:bg-accent-active",
  ghost: "text-ink-2 hover:text-ink hover:bg-raised border border-transparent",
  danger:
    "text-[var(--status-error)] hover:bg-[color-mix(in_srgb,var(--status-error)_10%,transparent)] border border-transparent",
} as const;
const sizes = {
  sm: "h-7 px-2.5 text-[12px]",
  md: "h-8 px-3 text-[13px]",
} as const;

export function Button({
  variant = "ghost",
  size = "md",
  className = "",
  ...rest
}: Props): JSX.Element {
  return (
    <button
      className={`${base} ${variants[variant]} ${sizes[size]} ${className}`}
      {...rest}
    />
  );
}
