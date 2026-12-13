import { AnimatePresence, motion } from "framer-motion";
import { Eye, EyeOff, X } from "lucide-react";
import {
  forwardRef,
  useEffect,
  useState,
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type ReactNode,
} from "react";

type Variant = "primary" | "subtle" | "ghost" | "danger" | "outline";
type Size = "sm" | "md" | "lg";

const variantClass: Record<Variant, string> = {
  primary:
    "bg-brand text-[#03120f] shadow-[0_10px_30px_-12px_var(--brand)] hover:brightness-110 active:brightness-95",
  subtle: "bg-panel-strong text-fg border border-line hover:border-brand/40 hover:bg-brand-soft/60",
  ghost: "text-muted hover:text-fg hover:bg-fg/5",
  danger: "bg-danger text-white hover:brightness-110",
  outline: "border border-line text-fg hover:border-brand/50 hover:bg-brand-soft/40",
};

const sizeClass: Record<Size, string> = {
  sm: "h-8 px-3 text-xs gap-1.5 rounded-lg",
  md: "h-10 px-4 text-[13px] gap-2 rounded-xl",
  lg: "h-12 px-5 text-sm gap-2.5 rounded-xl",
};

export function Button({
  variant = "primary",
  size = "md",
  className = "",
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; size?: Size }) {
  return (
    <button
      {...rest}
      className={`no-drag inline-flex select-none items-center justify-center font-medium transition-all duration-200 disabled:pointer-events-none disabled:opacity-50 ${variantClass[variant]} ${sizeClass[size]} ${className}`}
    >
      {children}
    </button>
  );
}

export function IconButton({
  label,
  active = false,
  className = "",
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; active?: boolean }) {
  return (
    <button
      {...rest}
      aria-label={label}
      title={label}
      className={`no-drag group relative grid size-10 place-items-center rounded-xl transition-all duration-200 ${
        active
          ? "bg-brand-soft text-brand"
          : "text-muted hover:bg-fg/5 hover:text-fg"
      } ${className}`}
    >
      {children}
      <span className="pointer-events-none absolute left-full z-50 ml-2 hidden whitespace-nowrap rounded-lg border border-line bg-panel px-2 py-1 text-[11px] font-medium text-fg opacity-0 shadow-lg transition-opacity duration-150 group-hover:opacity-100 lg:block">
        {label}
      </span>
    </button>
  );
}

/** Application mark: the same artwork the installer icons use. */
export function Logo({ size = 44, className = "" }: { size?: number; className?: string }) {
  return (
    <img
      src="/logo.png"
      alt="xvv"
      width={size}
      height={size}
      draggable={false}
      className={`select-none rounded-2xl shadow-[0_16px_40px_-18px_var(--brand)] ${className}`}
      style={{ width: size, height: size }}
    />
  );
}

export const TextField = forwardRef<
  HTMLInputElement,
  InputHTMLAttributes<HTMLInputElement> & {
    icon?: ReactNode;
    trailing?: ReactNode;
    invalid?: boolean;
  }
>(function TextField({ icon, trailing, invalid, className = "", ...rest }, ref) {
  return (
    <div
      className={`no-drag group flex h-11 items-center gap-2.5 rounded-xl border bg-bg-soft/60 px-3 transition-all duration-200 focus-within:bg-bg-soft ${
        invalid
          ? "border-danger/60 focus-within:border-danger focus-within:shadow-[0_0_0_3px_color-mix(in_oklab,var(--danger)_16%,transparent)]"
          : "border-line focus-within:border-brand/60 focus-within:shadow-[0_0_0_3px_var(--brand-soft)]"
      } ${className}`}
    >
      {icon && <span className="shrink-0 text-muted transition-colors group-focus-within:text-brand">{icon}</span>}
      <input
        ref={ref}
        {...rest}
        className="h-full w-full min-w-0 bg-transparent text-[13px] text-fg outline-none placeholder:text-muted/60"
      />
      {trailing}
    </div>
  );
});

export function PasswordField({
  readOnly,
  value,
  onChange,
  placeholder,
  autoFocus,
  invalid,
  icon,
  onEnter,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  autoFocus?: boolean;
  invalid?: boolean;
  icon?: ReactNode;
  /** Called when Enter is pressed in the field; mirrors the submit button. */
  onEnter?: () => void;
  readOnly?: boolean;
}) {
  const [show, setShow] = useState(false);
  return (
    <TextField
      readOnly={readOnly}
      icon={icon}
      invalid={invalid}
      autoFocus={autoFocus}
      type={show ? "text" : "password"}
      value={value}
      placeholder={placeholder}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          onEnter?.();
        }
      }}
      trailing={
        <button
          type="button"
          onClick={() => setShow((s) => !s)}
          className="grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors hover:bg-fg/5 hover:text-fg"
          aria-label={show ? "隐藏密码" : "显示密码"}
          title={show ? "隐藏密码" : "显示密码"}
        >
          {show ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
        </button>
      }
    />
  );
}

export function Modal({
  open,
  onClose,
  title,
  description,
  children,
  width = "max-w-md",
  footer,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  description?: string;
  children: ReactNode;
  width?: string;
  footer?: ReactNode;
}) {
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  return (
    <AnimatePresence>
      {open && (
        <div className="fixed inset-0 z-[150] grid place-items-center p-6">
          <motion.div
            className="absolute inset-0 bg-black/55 backdrop-blur-[6px]"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.2 }}
            onClick={onClose}
          />
          <motion.div
            role="dialog"
            aria-modal="true"
            initial={{ opacity: 0, y: 18, scale: 0.97 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 12, scale: 0.98 }}
            transition={{ type: "spring", stiffness: 380, damping: 32 }}
            className={`relative z-10 w-full ${width} overflow-hidden rounded-[1.4rem] border border-line bg-panel shadow-[0_40px_120px_-40px_rgba(0,0,0,0.8)]`}
          >
            <div className="pointer-events-none absolute inset-x-0 top-0 h-px bg-gradient-to-r from-transparent via-brand/50 to-transparent" />
            <div className="flex items-start justify-between gap-4 px-6 pb-1 pt-5">
              <div>
                <h2 className="text-[15px] font-semibold tracking-tight">{title}</h2>
                {description && <p className="mt-1 text-xs leading-relaxed text-muted">{description}</p>}
              </div>
              <button
                onClick={onClose}
                aria-label="关闭"
                title="关闭"
                className="grid size-8 shrink-0 place-items-center rounded-lg text-muted transition-colors hover:bg-fg/5 hover:text-fg"
              >
                <X className="size-4" />
              </button>
            </div>
            <div className="max-h-[70vh] overflow-y-auto px-6 py-4">{children}</div>
            {footer && <div className="flex items-center justify-end gap-2 border-t border-line bg-bg-soft/40 px-6 py-4">{footer}</div>}
          </motion.div>
        </div>
      )}
    </AnimatePresence>
  );
}

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="space-y-3">
      <h3 className="text-[11px] font-semibold uppercase tracking-[0.14em] text-muted">{title}</h3>
      {children}
    </section>
  );
}
