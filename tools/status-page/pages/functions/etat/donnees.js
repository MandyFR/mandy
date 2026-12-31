/** The numbers are the Worker's (../../../src/index.js). */
export const onRequest = ({ request, env }) => env.STATUS.fetch(request)
