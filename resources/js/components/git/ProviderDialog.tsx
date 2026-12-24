import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';

export interface KindOption {
    value: 'github' | 'forgejo';
    label: string;
}

/** Connects a Git account; the hub saves it only once its token has answered. */
export default function ProviderDialog({
    open,
    kinds,
    onClose,
}: {
    open: boolean;
    kinds: KindOption[];
    onClose: () => void;
}) {
    const [kind, setKind] = useState<KindOption['value']>('github');
    const github = kind === 'github';

    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Connect account"
            description="The token is checked first, stored encrypted, and only ever reads."
        >
            <Form
                action="/git"
                method="post"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-3"
            >
                {({ errors, processing }) => (
                    <>
                        <SelectField
                            label="Provider"
                            name="kind"
                            value={kind}
                            onChange={(event) => setKind(event.target.value as KindOption['value'])}
                            options={kinds}
                            error={errors.kind}
                        />
                        <Field
                            label="Name"
                            name="name"
                            placeholder={github ? 'GitHub' : 'Home Forgejo'}
                            maxLength={100}
                            error={errors.name}
                        />
                        <Field
                            label={github ? 'Address (optional)' : 'Address'}
                            name="base_url"
                            inputMode="url"
                            placeholder={github ? 'https://github.com' : 'https://git.example.com'}
                            error={errors.base_url}
                        />
                        <Field
                            label="Access token"
                            name="token"
                            type="password"
                            autoComplete="off"
                            error={errors.token}
                        />
                        <p className="text-xs text-fg-muted">
                            {github ? (
                                <>
                                    Use a fine-grained token limited to the repositories you deploy, with{' '}
                                    <b className="font-medium text-fg">Contents: Read-only</b>. GitHub adds Metadata by
                                    itself.
                                </>
                            ) : (
                                <>
                                    Create it under Settings › Applications with{' '}
                                    <b className="font-medium text-fg">read:repository</b> and{' '}
                                    <b className="font-medium text-fg">read:user</b>.
                                </>
                            )}
                        </p>
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>
                                {processing ? 'Checking the token…' : 'Connect account'}
                            </Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
