// Written by Kone Tshivhinda & Claude
// Generated from contracts/openapi/narrative.v1.yaml by tools/sdk-gen. Do not edit by hand.
// Run `npm run generate:sdk` after changing the contract; `npm run check:sdk` fails on drift.

export type paths = {
    "/health": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Liveness and database reachability
         * @description Answers 200 when the service is up and can reach its database, otherwise 503.
         */
        get: operations["getHealth"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/v1/client-styles/{clientId}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Get per-client narrative style config */
        get: operations["getClientStyle"];
        /** Upsert per-client narrative style config */
        put: operations["putClientStyle"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/v1/meta": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Build and contract metadata
         * @description Returns the service name, crate version, stage, and supported contract versions.
         */
        get: operations["getMeta"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/v1/narratives": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** List generated narratives */
        get: operations["listNarratives"];
        put?: never;
        /** Generate a deterministic or guarded narrative */
        post: operations["generateNarrative"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/v1/narratives/check": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Check candidate narrative text against the strict number guard and style rules */
        post: operations["checkNarrative"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/v1/templates": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** List narrative templates */
        get: operations["listTemplates"];
        put?: never;
        /** Create a narrative template */
        post: operations["createTemplate"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
};
export type webhooks = Record<string, never>;
export type components = {
    schemas: {
        /** @enum {string} */
        ActivityKind: "email_sent" | "email_received" | "meeting" | "call" | "document_edit" | "document_view" | "web_research" | "desktop_focus" | "manual_entry";
        CheckNarrativeRequest: {
            allowedUnits?: number[];
            candidateText: string;
            citedEventIds: string[];
            clientId?: string;
            dates?: string[];
            durationsSeconds?: number[];
            evidenceEventIds: string[];
            evidenceTexts?: string[];
        };
        CheckNarrativeResponse: {
            checkedTokens: number;
            guardPassed: boolean;
            passed: boolean;
            stylePassed: boolean;
            styleViolations: string[];
            violations: string[];
        };
        ClientStyle: {
            clientId: string;
            maxLength: number;
            preferActiveVoice: boolean;
            prohibitedTerms: string[];
            /** @enum {string} */
            tone: "formal" | "concise" | "detailed";
            /** Format: date-time */
            updatedAt: string;
        };
        GenerateNarrativeRequest: {
            activityKind: components["schemas"]["ActivityKind"];
            candidateText?: string;
            citedEventIds: string[];
            clientId: string;
            /** Format: date */
            date: string;
            documentTitle?: string;
            durationSeconds: number;
            evidenceTexts?: string[];
            matterId: string;
            matterReference?: string;
            participants?: string[];
            subjectTitle?: string;
            templateKey?: string;
        };
        Meta: {
            contracts: {
                activityEvent: string;
                narrative: string;
            };
            name: string;
            /** @enum {string} */
            stage: "pre-alpha" | "alpha" | "beta" | "stable";
            version: string;
        };
        Narrative: {
            citedEventIds: string[];
            clientId: string;
            /** Format: date-time */
            createdAt: string;
            fallbackUsed: boolean;
            guardPassed: boolean;
            /** Format: uuid */
            id: string;
            matterId: string;
            renderedText: string;
            templateKey: string;
        };
        NarrativeTemplate: {
            active: boolean;
            activityKind: string;
            /** Format: date-time */
            createdAt: string;
            /** Format: uuid */
            id: string;
            pattern: string;
            templateKey: string;
            /** Format: date-time */
            updatedAt: string;
        };
        NewNarrativeTemplate: {
            /** @default true */
            active: boolean;
            /** @enum {string} */
            activityKind: "email_sent" | "email_received" | "meeting" | "call" | "document_edit" | "document_view" | "web_research" | "desktop_focus" | "manual_entry";
            pattern: string;
            templateKey: string;
        };
        Problem: {
            detail?: string;
            status: number;
            title: string;
            /** Format: uri */
            type: string;
        };
        PutClientStyle: {
            maxLength: number;
            preferActiveVoice: boolean;
            prohibitedTerms: string[];
            /** @enum {string} */
            tone: "formal" | "concise" | "detailed";
        };
    };
    responses: {
        /** @description Duplicate key within the caller's firm. */
        Conflict: {
            headers: {
                [name: string]: unknown;
            };
            content: {
                "application/problem+json": components["schemas"]["Problem"];
            };
        };
        /** @description Caller lacks the required token kind or permission. */
        Forbidden: {
            headers: {
                [name: string]: unknown;
            };
            content: {
                "application/problem+json": components["schemas"]["Problem"];
            };
        };
        /** @description Malformed request or validation failure. */
        Invalid: {
            headers: {
                [name: string]: unknown;
            };
            content: {
                "application/problem+json": components["schemas"]["Problem"];
            };
        };
        /** @description Resource not found in the caller's firm. */
        NotFound: {
            headers: {
                [name: string]: unknown;
            };
            content: {
                "application/problem+json": components["schemas"]["Problem"];
            };
        };
        /** @description Request body exceeds the 64 KiB limit. */
        TooLarge: {
            headers: {
                [name: string]: unknown;
            };
            content: {
                "application/problem+json": components["schemas"]["Problem"];
            };
        };
        /** @description Missing or invalid internal token. */
        Unauthenticated: {
            headers: {
                [name: string]: unknown;
            };
            content: {
                "application/problem+json": components["schemas"]["Problem"];
            };
        };
        /** @description Database unavailable. */
        Unavailable: {
            headers: {
                [name: string]: unknown;
            };
            content: {
                "application/problem+json": components["schemas"]["Problem"];
            };
        };
    };
    parameters: never;
    requestBodies: never;
    headers: never;
    pathItems: never;
};
export type $defs = Record<string, never>;
export interface operations {
    getHealth: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description Up. */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": {
                        /** @constant */
                        status: "ok";
                    };
                };
            };
            /** @description The database cannot be reached. */
            503: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/problem+json": components["schemas"]["Problem"];
                };
            };
        };
    };
    getClientStyle: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                clientId: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description Client style configuration. */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClientStyle"];
                };
            };
            400: components["responses"]["Invalid"];
            401: components["responses"]["Unauthenticated"];
            403: components["responses"]["Forbidden"];
            404: components["responses"]["NotFound"];
            503: components["responses"]["Unavailable"];
        };
    };
    putClientStyle: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                clientId: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PutClientStyle"];
            };
        };
        responses: {
            /** @description Client style configuration updated. */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClientStyle"];
                };
            };
            400: components["responses"]["Invalid"];
            401: components["responses"]["Unauthenticated"];
            403: components["responses"]["Forbidden"];
            413: components["responses"]["TooLarge"];
            503: components["responses"]["Unavailable"];
        };
    };
    getMeta: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description Metadata. */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Meta"];
                };
            };
        };
    };
    listNarratives: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description The firm's generated narratives. */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Narrative"][];
                };
            };
            401: components["responses"]["Unauthenticated"];
            403: components["responses"]["Forbidden"];
            503: components["responses"]["Unavailable"];
        };
    };
    generateNarrative: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["GenerateNarrativeRequest"];
            };
        };
        responses: {
            /** @description Narrative generated and persisted. */
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Narrative"];
                };
            };
            400: components["responses"]["Invalid"];
            401: components["responses"]["Unauthenticated"];
            403: components["responses"]["Forbidden"];
            413: components["responses"]["TooLarge"];
            503: components["responses"]["Unavailable"];
        };
    };
    checkNarrative: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["CheckNarrativeRequest"];
            };
        };
        responses: {
            /** @description Guard and style check result. */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CheckNarrativeResponse"];
                };
            };
            400: components["responses"]["Invalid"];
            401: components["responses"]["Unauthenticated"];
            403: components["responses"]["Forbidden"];
            413: components["responses"]["TooLarge"];
            503: components["responses"]["Unavailable"];
        };
    };
    listTemplates: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description The firm's narrative templates. */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NarrativeTemplate"][];
                };
            };
            401: components["responses"]["Unauthenticated"];
            403: components["responses"]["Forbidden"];
            503: components["responses"]["Unavailable"];
        };
    };
    createTemplate: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NewNarrativeTemplate"];
            };
        };
        responses: {
            /** @description Template created. */
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NarrativeTemplate"];
                };
            };
            400: components["responses"]["Invalid"];
            401: components["responses"]["Unauthenticated"];
            403: components["responses"]["Forbidden"];
            409: components["responses"]["Conflict"];
            413: components["responses"]["TooLarge"];
            503: components["responses"]["Unavailable"];
        };
    };
}
