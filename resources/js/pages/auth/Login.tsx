import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import CopyBlock from '@/components/ui/CopyBlock';
import AuthLayout from '@/layouts/AuthLayout';

interface SignInProvider {
    uuid: string;
    label: string;
}

export default function Login({
    providers,
    wayOut,
}: {
    providers: SignInProvider[];
    /** Set while password logins are off: the command that allows them again. */
    wayOut: string | null;
}) {
    return (
        <AuthLayout title="Log in">
            {wayOut === null && (
                <Form action="/login" method="post" className="space-y-3" resetOnError={['password']}>
                    {({ errors, processing }) => (
                        <>
                            <Field
                                label="Email"
                                name="email"
                                type="email"
                                autoComplete="username"
                                autoFocus
                                error={errors.email}
                            />
                            <Field
                                label="Password"
                                name="password"
                                type="password"
                                autoComplete="current-password"
                                error={errors.password}
                            />
                            <button className="btn w-full" disabled={processing}>
                                Log in
                            </button>
                        </>
                    )}
                </Form>
            )}
            {providers.length > 0 && (
                <div className={wayOut === null ? 'space-y-2 border-t border-line pt-4' : 'space-y-2'}>
                    {providers.map((provider) => (
                        // A plain link: the answer is a redirect to another site.
                        <a
                            key={provider.uuid}
                            href={`/auth/sso/${provider.uuid}/redirect`}
                            className="btn-ghost h-auto min-h-9 w-full py-1.5 text-center wrap-anywhere whitespace-normal"
                        >
                            {provider.label}
                        </a>
                    ))}
                </div>
            )}
            {wayOut !== null && (
                <details className="border-t border-line pt-4 text-sm">
                    <summary className="cursor-pointer text-fg-muted hover:text-fg">Can&apos;t sign in?</summary>
                    <div className="space-y-2">
                        <p className="text-fg-muted">
                            Password logins are off. To allow them again, run this on the hub&apos;s machine as the user
                            that runs the hub.
                        </p>
                        <CopyBlock text={wayOut} />
                    </div>
                </details>
            )}
        </AuthLayout>
    );
}
