import { Toaster as Sonner, type ToasterProps } from "sonner";

// This app is committed dark-only (docs/SPEC.md decision #16) -- no
// next-themes toggle to read from, so theme is hardcoded rather than
// detected.
function Toaster({ ...props }: ToasterProps) {
  return (
    <Sonner
      theme="dark"
      className="toaster group"
      style={
        {
          "--normal-bg": "var(--popover)",
          "--normal-text": "var(--popover-foreground)",
          "--normal-border": "var(--border)",
        } as React.CSSProperties
      }
      {...props}
    />
  );
}

export { Toaster };
