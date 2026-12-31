package app.yoru.phone;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.util.Log;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyFactory;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.PrivateKey;
import java.security.SecureRandom;
import java.security.interfaces.ECPublicKey;
import java.security.spec.ECGenParameterSpec;
import java.security.spec.PKCS8EncodedKeySpec;
import java.util.Base64;
import java.util.UUID;
import org.json.JSONException;
import org.json.JSONObject;

public final class Push extends BroadcastReceiver {
    private static final String GOOGLE = "com.google.android.gms";
    private static final String REGISTER = "com.google.android.c2dm.intent.REGISTER";
    private static final String REGISTRATION = "com.google.android.c2dm.intent.REGISTRATION";
    private static final String RECEIVE = "com.google.android.c2dm.intent.RECEIVE";
    private static final String ENDPOINT = "https://fcm.googleapis.com/fcm/send/";
    private static final String KEPT = "push";
    private static final String SERVER = "server";
    private static final String NAME = "name";
    private static final String TOKEN = "token";
    private static final String PRIVATE = "private";
    private static final String POINT = "point";
    private static final String AUTH = "auth";

    static void follow(Context app, String server) {
        SharedPreferences kept = kept(app);
        if (server.equals(kept.getString(SERVER, null)) && kept.contains(TOKEN)) {
            tell(kept);
            return;
        }
        String name = "wp:" + UUID.randomUUID();
        try {
            KeyPairGenerator maker = KeyPairGenerator.getInstance("EC");
            maker.initialize(new ECGenParameterSpec(Sealed.CURVE));
            KeyPair pair = maker.generateKeyPair();
            byte[] auth = new byte[Sealed.AUTH];
            new SecureRandom().nextBytes(auth);
            kept.edit().clear()
                    .putString(SERVER, server)
                    .putString(NAME, name)
                    .putString(PRIVATE, letters(pair.getPrivate().getEncoded()))
                    .putString(POINT, letters(Sealed.point((ECPublicKey) pair.getPublic())))
                    .putString(AUTH, letters(auth))
                    .apply();
            Intent nobody = new Intent().setPackage("app.yoru.nobody");
            app.startService(new Intent(REGISTER).setPackage(GOOGLE)
                    .putExtra("scope", "GCM")
                    .putExtra("sender", server)
                    .putExtra("subscription", server)
                    .putExtra("X-subscription", server)
                    .putExtra("subtype", name)
                    .putExtra("X-subtype", name)
                    .putExtra("app", PendingIntent.getBroadcast(app, 0, nobody, PendingIntent.FLAG_IMMUTABLE)));
        } catch (GeneralSecurityException | SecurityException | IllegalStateException err) {
            Log.w(Main.TAG, "push isn't possible here", err);
        }
    }

    static void forget(Context app) {
        kept(app).edit().clear().apply();
    }

    @Override
    public void onReceive(Context app, Intent said) {
        if (REGISTRATION.equals(said.getAction())) {
            registered(app, said);
        } else if (RECEIVE.equals(said.getAction())) {
            received(app, said);
        }
    }

    private static void registered(Context app, Intent said) {
        String token = said.getStringExtra("registration_id");
        SharedPreferences kept = kept(app);
        if (token == null || token.isEmpty() || !kept.contains(SERVER)) {
            Log.w(Main.TAG, "Google gave no push address: " + said.getStringExtra("error"));
            return;
        }
        kept.edit().putString(TOKEN, token.substring(token.lastIndexOf('|') + 1)).apply();
        Log.i(Main.TAG, "push is ready");
        if (Main.isReady()) {
            tell(kept);
        }
    }

    private static void tell(SharedPreferences kept) {
        Main.pushed(ENDPOINT + kept.getString(TOKEN, ""), kept.getString(POINT, ""), kept.getString(AUTH, ""));
    }

    private static void received(Context app, Intent said) {
        byte[] sealed = said.getByteArrayExtra("rawData");
        SharedPreferences kept = kept(app);
        String name = said.getStringExtra("subtype");
        if (sealed == null || !kept.contains(TOKEN) || (name != null && !name.equals(kept.getString(NAME, null)))) {
            return;
        }
        try {
            PrivateKey mine = KeyFactory.getInstance("EC")
                    .generatePrivate(new PKCS8EncodedKeySpec(bytes(kept.getString(PRIVATE, ""))));
            byte[] open = Sealed.open(
                    sealed, mine, bytes(kept.getString(POINT, "")), bytes(kept.getString(AUTH, "")));
            JSONObject note = new JSONObject(new String(open, StandardCharsets.UTF_8)).getJSONObject("notification");
            if (Main.isVisible() || Alerts.switchedOff(app) || !Alerts.allowed(app)) {
                return;
            }
            Alerts.show(app, note.getString("tag"), note.getString("title"), note.optString("body"),
                    link(note.optString("navigate")), "");
        } catch (GeneralSecurityException | JSONException | IllegalArgumentException err) {
            Log.w(Main.TAG, "a push couldn't be read", err);
        }
    }

    static String link(String address) {
        Uri page = Uri.parse(address);
        String path = page.getEncodedPath() == null ? "/" : page.getEncodedPath();
        return "yoru:" + path + (page.getEncodedQuery() == null ? "" : "?" + page.getEncodedQuery());
    }

    private static SharedPreferences kept(Context app) {
        return app.getSharedPreferences(KEPT, Context.MODE_PRIVATE);
    }

    private static String letters(byte[] bytes) {
        return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes);
    }

    private static byte[] bytes(String letters) {
        return Base64.getUrlDecoder().decode(letters);
    }
}
