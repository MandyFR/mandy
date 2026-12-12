/**
 * The message id of a choice's label: `setting.<key>.choice.<slug>`. The slug is the value lowercased, every run of
 * characters outside a-z and 0-9 turned into one `_`, and the ends trimmed of `_`. A leading `-` or `+` is spelled out
 * first (`minus_`, `plus_`), so `-0.5` and `+0.5` do not share an id. launcher/scripts/check_i18n.py
 * (`choice_id`) applies the same rule to the values in settings.rs; both are tested with the same samples.
 */
export function choiceId(key: string, value: string): string {
  const slug = value
    .replace(/^-/, 'minus_')
    .replace(/^\+/, 'plus_')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '_')
    .replace(/^_+|_+$/g, '')
  return `setting.${key}.choice.${slug}`
}
