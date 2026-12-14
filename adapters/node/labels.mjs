// Lifecycle label profile: Unicode scalar values, no C0/C1 controls, UTF-8 byte limit.
export function validLabel(value, limit) {
  return typeof value === 'string' && value.length > 0 &&
    Buffer.byteLength(value, 'utf8') <= limit &&
    !/[\u0000-\u001f\u007f-\u009f\ud800-\udfff]/u.test(value);
}
