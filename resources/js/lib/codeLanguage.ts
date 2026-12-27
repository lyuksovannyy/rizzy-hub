import type { CodeLanguage } from '@/components/ui/CodeEditor';

/** How the editor colours a file, by its name. */
export function languageOf(path: string): CodeLanguage {
    if (/\.ya?ml$/.test(path)) return 'yaml';
    if (/\.(ini|conf|toml|env|properties)$|(^|\/)\.env/.test(path)) return 'ini';
    return /\.(sh|bash)$/.test(path) ? 'shell' : 'plaintext';
}
