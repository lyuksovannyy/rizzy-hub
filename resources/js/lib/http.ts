function xsrfToken(): string {
    const match = document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]*)/);
    return match ? decodeURIComponent(match[1]) : '';
}

/** POSTs JSON with the CSRF token Laravel sets in the XSRF-TOKEN cookie. */
export async function postJson<T>(url: string, body?: unknown, headers: Record<string, string> = {}): Promise<T> {
    const response = await fetch(url, {
        method: 'POST',
        credentials: 'same-origin',
        headers: {
            Accept: 'application/json',
            'Content-Type': 'application/json',
            'X-XSRF-TOKEN': xsrfToken(),
            'X-Requested-With': 'XMLHttpRequest',
            ...headers,
        },
        body: body === undefined ? '{}' : JSON.stringify(body),
    });

    if (!response.ok) {
        throw new Error(`Request failed (${response.status})`);
    }

    return (await response.json()) as T;
}

/** GETs JSON from one of the hub's own routes. */
export async function getJson<T>(url: string, headers: Record<string, string> = {}): Promise<T> {
    const response = await fetch(url, {
        credentials: 'same-origin',
        headers: { Accept: 'application/json', 'X-Requested-With': 'XMLHttpRequest', ...headers },
    });

    if (!response.ok) {
        throw new Error(`Request failed (${response.status})`);
    }

    return (await response.json()) as T;
}

export interface HubAnswer<T> {
    ok: boolean;
    /** 0 when the hub didn't answer at all. */
    status: number;
    body: T;
    /** What the hub says went wrong. */
    error: string | null;
}

/** Sends JSON or bytes to one of the hub's own routes. A refusal is an answer here, not an exception. */
export async function sendJson<T>(
    method: 'GET' | 'POST' | 'PUT' | 'DELETE',
    url: string,
    body?: string | Blob,
    headers: Record<string, string> = {},
): Promise<HubAnswer<T>> {
    const type = body instanceof Blob ? 'application/octet-stream' : 'application/json';
    try {
        const response = await fetch(url, {
            method,
            credentials: 'same-origin',
            headers: {
                Accept: 'application/json',
                'X-XSRF-TOKEN': xsrfToken(),
                'X-Requested-With': 'XMLHttpRequest',
                ...(method !== 'GET' && { 'Content-Type': type }),
                ...headers,
            },
            ...(method !== 'GET' && { body: body ?? '{}' }),
        });
        const text = await response.text();
        const answer = (text.startsWith('{') ? JSON.parse(text) : {}) as T & { error?: string; message?: string };

        return {
            ok: response.ok,
            status: response.status,
            body: answer,
            error: answer.error ?? answer.message ?? null,
        };
    } catch {
        return { ok: false, status: 0, body: {} as T, error: null };
    }
}
