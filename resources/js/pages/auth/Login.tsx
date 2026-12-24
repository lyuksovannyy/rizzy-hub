import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import AuthLayout from '@/layouts/AuthLayout';

interface SignInProvider {
    uuid: string;
    label: string;
}

export default function Login({ providers }: { providers: SignInProvider[] }) {
    return (
        <AuthLayout title="Log in">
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
            {providers.length > 0 && (
                <div className="space-y-2 border-t border-line pt-4">
                    {providers.map((provider) => (
                        // A plain link: the answer is a redirect to another site.
                        <a
                            key={provider.uuid}
                            href={`/auth/sso/${provider.uuid}/redirect`}
                            className="btn-ghost w-full"
                        >
                            {provider.label}
                        </a>
                    ))}
                </div>
            )}
        </AuthLayout>
    );
}
