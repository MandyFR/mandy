import js from '@eslint/js'
import { defineConfig } from 'eslint/config'
import svelte from 'eslint-plugin-svelte'
import globals from 'globals'
import ts from 'typescript-eslint'
import svelteConfig from './svelte.config.js'

export default defineConfig(
  { ignores: ['dist', 'src-tauri', 'native', '.pnpm-store'] },
  js.configs.recommended,
  ts.configs.recommended,
  svelte.configs.recommended,
  svelte.configs.prettier,
  { languageOptions: { globals: { ...globals.browser } } },
  {
    files: ['**/*.ts', '**/*.svelte'],
    languageOptions: { parserOptions: { projectService: true, extraFileExtensions: ['.svelte'] } },
  },
  {
    files: ['**/*.svelte', '**/*.svelte.ts', '**/*.svelte.js'],
    languageOptions: { parserOptions: { parser: ts.parser, svelteConfig } },
  },
  {
    rules: {
      '@typescript-eslint/no-explicit-any': 'error',
      'svelte/no-at-html-tags': 'error',
      'no-restricted-properties': [
        'error',
        { property: 'innerHTML', message: 'No innerHTML: render with Svelte' },
        { property: 'outerHTML', message: 'No innerHTML: render with Svelte' },
      ],
    },
  },
  {
    // Runtime code only: the build-time packages (and Node) stay available to the tests and the config files.
    files: ['src/**/*.ts', 'src/**/*.svelte'],
    ignores: ['**/*.test.ts', 'vitest-setup.ts'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              // Forbids every specifier except relative ones, svelte, svelte/*, @tauri-apps/api, @tauri-apps/api/* and
              // @tauri-apps/plugin-dialog; node:* and every other package fall under it. (A gitignore-style group with
              // negations cannot do it: a re-included path stays excluded when its parent, here the @tauri-apps
              // scope or '.', matched the first pattern.)
              regex: '^(?!\\.{1,2}(/|$)|svelte(/|$)|@tauri-apps/api(/|$)|@tauri-apps/plugin-dialog$)',
              message: 'Runtime imports are limited to svelte and the two Tauri packages',
            },
          ],
        },
      ],
    },
  },
)
