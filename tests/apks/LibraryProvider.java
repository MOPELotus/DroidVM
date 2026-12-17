package org.droidvm.library;

import android.content.ComponentName;
import android.content.Context;
import android.content.pm.PackageManager;
import android.content.pm.ProviderInfo;
import android.content.res.XmlResourceParser;

import java.io.IOException;

import org.xmlpull.v1.XmlPullParserException;

import org.droidvm.lifecycle.ProbeProvider;

/** A bundled library may have a different Java package from its host. */
public final class LibraryProvider extends ProbeProvider {
    private static final String FIRST = "org.droidvm.lifecycle.probe";
    private static final String OTHER = "org.droidvm.lifecycle.other";

    @Override public boolean onCreate() {
        if (!super.onCreate()) return false;
        Context context = getContext();
        PackageManager pm = context.getPackageManager();
        ProviderInfo info = pm.resolveContentProvider(FIRST, PackageManager.GET_META_DATA);
        if (info == null || info.exported || info.applicationInfo == null
                || !LibraryProvider.class.getName().equals(info.name)
                || !context.getPackageName().equals(info.packageName)
                || !FIRST.equals(info.authority)) {
            throw new IllegalStateException("provider identity");
        }
        int resource = info.metaData.getInt("example.Resource");
        if (resource == 0 || info.metaData.getInt("example.Resource", -1) != resource
                || info.metaData.getInt("example.Start", -2) != -2
                || info.metaData.getInt("missing", -3) != -3) {
            throw new IllegalStateException("metadata resource");
        }
        if (!"androidx.startup".equals(info.metaData.getString("example.Start", ""))
                || !"example.Start".equals(info.metaData.keySet().iterator().next())) {
            throw new IllegalStateException("provider metadata");
        }
        try {
            checkPaths(pm, info, resource);
        } catch (IOException | XmlPullParserException e) {
            throw new IllegalStateException(e);
        }
        ProviderInfo other = pm.resolveContentProvider("0@" + OTHER, 0);
        if (other == null || other.metaData != null
                || !(FIRST + ";" + OTHER).equals(other.authority)
                || pm.resolveContentProvider("ORG.droidvm.lifecycle.probe", 0) != null
                || pm.resolveContentProvider("org.droidvm.lifecycle.disabled", 0) != null) {
            throw new IllegalStateException("authority lookup");
        }
        try {
            ComponentName name = new ComponentName(context, LibraryProvider.class);
            ProviderInfo byName = pm.getProviderInfo(name, PackageManager.GET_META_DATA);
            if (!FIRST.equals(byName.authority)
                    || !"androidx.startup".equals(byName.metaData.getString("example.Start"))) {
                throw new IllegalStateException("component lookup");
            }
        } catch (PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
        return true;
    }

    private static void checkPaths(PackageManager pm, ProviderInfo info, int resource)
            throws IOException, XmlPullParserException {
        XmlResourceParser paths = info.loadXmlMetaData(pm, "example.Resource");
        XmlResourceParser second = pm.getXml(info.packageName, resource, info.applicationInfo);
        if (paths == null || second == null || paths == second
                || info.loadXmlMetaData(pm, "missing") != null
                || paths.next() != XmlResourceParser.START_DOCUMENT
                || paths.next() != XmlResourceParser.START_TAG
                || paths.getDepth() != 1 || !"paths".equals(paths.getName())
                || second.next() != XmlResourceParser.START_DOCUMENT
                || second.next() != XmlResourceParser.START_TAG
                || paths.getName() != second.getName()) {
            throw new IllegalStateException("XML parser identity");
        }
        second.close();
        if (paths.next() != XmlResourceParser.START_TAG || paths.getDepth() != 2
                || !"cache-path".equals(paths.getName())
                || !"reports".equals(paths.getAttributeValue(null, "name"))
                || !"reports/".equals(paths.getAttributeValue(null, "path"))
                || paths.getAttributeValue(null, "missing") != null
                || paths.next() != XmlResourceParser.END_TAG || paths.getDepth() != 2
                || paths.next() != XmlResourceParser.END_TAG || paths.getDepth() != 1
                || paths.next() != XmlResourceParser.END_DOCUMENT) {
            throw new IllegalStateException("XML paths");
        }
        paths.close();
    }
}
