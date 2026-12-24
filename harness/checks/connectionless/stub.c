/* A lobby that does nothing, for the negative test: every datagram is dropped
   without a word, and nothing is ever forgotten. */
void SV_PacketEvent( netadr_t from, msg_t *msg ) {}
static void DriverForget( client_t *drop ) {}
