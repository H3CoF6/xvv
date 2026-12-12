export type Rule = { id: string; label: string; test: (pw: string) => boolean };

export const PASSWORD_RULES: Rule[] = [
  { id: "length", label: "至少 8 个字符", test: (pw) => [...pw].length >= 8 },
  { id: "lowercase", label: "包含小写字母", test: (pw) => /[a-z]/.test(pw) },
  { id: "uppercase", label: "包含大写字母", test: (pw) => /[A-Z]/.test(pw) },
  { id: "digit", label: "包含数字", test: (pw) => /[0-9]/.test(pw) },
  { id: "symbol", label: "包含特殊符号", test: (pw) => /[^A-Za-z0-9]/.test(pw) },
];

export function evaluatePassword(pw: string) {
  const passed = PASSWORD_RULES.filter((r) => r.test(pw));
  return {
    ok: passed.length === PASSWORD_RULES.length,
    passed: passed.length,
    total: PASSWORD_RULES.length,
  };
}

/** 0..4 strength buckets for the meter. */
export function strengthLevel(pw: string) {
  const { passed } = evaluatePassword(pw);
  if (!pw) return 0;
  if (passed <= 2) return 1;
  if (passed === 3) return 2;
  if (passed === 4) return 3;
  return 4;
}
