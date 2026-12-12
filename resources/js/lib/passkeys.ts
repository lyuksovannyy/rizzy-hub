import { postJson } from './http';

type Result = { ok: boolean; message?: string; redirect?: string };

export function passkeysSupported(): boolean {
    return (
        typeof window !== 'undefined' &&
        window.isSecureContext &&
        typeof PublicKeyCredential !== 'undefined' &&
        'parseCreationOptionsFromJSON' in PublicKeyCredential
    );
}

export async function registerPasskey(name: string): Promise<Result> {
    const options = await postJson<{ publicKey: PublicKeyCredentialCreationOptionsJSON }>('/passkeys/options');
    const publicKey = PublicKeyCredential.parseCreationOptionsFromJSON(options.publicKey);
    const credential = (await navigator.credentials.create({ publicKey })) as PublicKeyCredential | null;

    if (!credential) {
        return { ok: false, message: 'No passkey was created.' };
    }

    return postJson<Result>('/passkeys', { name, credential: credential.toJSON() });
}

export async function unlockWithPasskey(): Promise<Result> {
    const options = await postJson<{ publicKey: PublicKeyCredentialRequestOptionsJSON }>('/unlock/passkey/options');
    const publicKey = PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey);
    const credential = (await navigator.credentials.get({ publicKey })) as PublicKeyCredential | null;

    if (!credential) {
        return { ok: false, message: 'No passkey was used.' };
    }

    return postJson<Result>('/unlock/passkey', credential.toJSON());
}
