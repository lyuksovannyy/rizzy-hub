/** What there is to say against a port, from `support::proxy_ports::Finding`. */
export interface PortFinding {
    /** An error is refused when the file is deployed or the domain saved. */
    severity: 'error' | 'warning';
    /** The Compose service that publishes it; null for a domain. */
    service: string | null;
    /** The other service, where two publish the same port. */
    other: string | null;
    /** The line in the whole file, from 1. */
    line: number | null;
    /** The line in the service's own piece of it, from 1. */
    block_line: number | null;
    port: number;
    /** The whole sentence. Never put together or cut in the browser. */
    message: string;
}

/** `GET /services/{service}/port-checks` */
export interface PortCheck {
    finding: PortFinding | null;
    /** About the public port of a TCP or UDP name. */
    public_finding: PortFinding | null;
}
