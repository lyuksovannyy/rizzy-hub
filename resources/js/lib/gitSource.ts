/** An address with a login in it, as `Address::parse` in `hub_ops::git` refuses it. */
const withLogin = /^\s*https?:\/\/[^/?#\s]*@/i;

/** What the hub says about such an address. It is said here: asking would put the login into its access log. */
export function loginProblem(typed: string, hasAccount: boolean): string | null {
    if (!withLogin.test(typed)) return null;

    return hasAccount
        ? 'Type owner/name, without a login.'
        : 'Leave the login out of the address. A private repository needs a connected account.';
}

/** The query that names a repository to `GET /git-files`, or null while what was typed names none yet. */
export function askable({
    provider,
    repository,
    url,
}: {
    /** A connected account; empty for a public address. */
    provider: string;
    repository: string;
    url: string;
}): string | null {
    if (loginProblem(provider ? repository : url, provider !== '')) return null;
    const address = /^https?:\/\/[^/\s]+\/\S+$/;
    if (!provider) {
        const typed = url.trim();
        return address.test(typed) ? `git_url=${encodeURIComponent(typed)}` : null;
    }
    const typed = repository.trim();
    if (!/^[\w.-]+\/[\w.-]+$/.test(typed) && !address.test(typed)) return null;

    return `git_provider=${provider}&repository=${encodeURIComponent(typed)}`;
}

/** Whether the hub takes this as the path of a file in a repository, as `file_path` in `support/git.rs` does. */
export const isFilePath = (path: string) =>
    path.length <= 300 &&
    path.split('/').every((part) => /^[A-Za-z0-9._-]{1,100}$/.test(part) && part !== '.' && part !== '..');

/** What the address of a repository is called in a sentence: `github.com/me/blog`. */
export const shortAddress = (url: string) => url.replace(/^https?:\/\//, '').replace(/\.git$/, '');

/** Where a file of the service's repository is read and written. */
export const fileUrl = (service: string, path: string) =>
    `/services/${service}/files/${path.split('/').map(encodeURIComponent).join('/')}`;
