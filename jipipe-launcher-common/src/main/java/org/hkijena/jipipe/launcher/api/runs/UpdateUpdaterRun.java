package org.hkijena.jipipe.launcher.api.runs;

import org.apache.commons.lang3.SystemUtils;
import org.hkijena.jipipe.api.AbstractJIPipeRunnable;
import org.hkijena.jipipe.extensions.settings.RuntimeSettings;
import org.hkijena.jipipe.launcher.api.JIPipeLauncherCommons;
import org.hkijena.jipipe.launcher.api.boostrap.JIPipeLauncherBoostrapRepo;
import org.hkijena.jipipe.launcher.api.repo.JIPipeInstanceDownload;
import org.hkijena.jipipe.launcher.api.repo.JIPipeInstanceDownloadResult;
import org.hkijena.jipipe.utils.ArchiveUtils;
import org.hkijena.jipipe.utils.PathUtils;
import org.hkijena.jipipe.utils.WebUtils;
import org.hkijena.jipipe.utils.json.JsonUtils;

import java.io.IOException;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.Objects;

public class UpdateUpdaterRun extends AbstractJIPipeRunnable {
    @Override
    public String getTaskLabel() {
        return "Update installer";
    }

    @Override
    public void run() {
        getProgressInfo().setLogToStdOut(true);
        JIPipeLauncherBoostrapRepo repo;
        try {
            Path tmpFile = RuntimeSettings.generateTempFile("JIPipeLauncherBoostrap", ".json");
            WebUtils.downloadNative(new URL(JIPipeLauncherCommons.getInstance().getSettings().getBoostrapRepositoryUrl()), tmpFile, "Query repository", getProgressInfo());
            repo = JsonUtils.readFromFile(tmpFile, JIPipeLauncherBoostrapRepo.class);
            Files.delete(tmpFile);
        }
        catch (Throwable e) {
            throw new RuntimeException(e);
        }

        JIPipeInstanceDownload installerDownload = repo.getLauncherUpdaterDownload();

        if(installerDownload == null) {
            getProgressInfo().log("--> No installer found!");
            return;
        }

        boolean needsUpdate = false;
        Path targetFile = JIPipeLauncherCommons.getInstance().getUpdaterJarPath();
        if(!Files.exists(targetFile) || !Files.isRegularFile(JIPipeLauncherCommons.getInstance().getUpdaterJarSha1Path())) {
            getProgressInfo().log(targetFile + " does not exist / not tagged with SHA1 -> download installer");
            needsUpdate = true;
        }
        else {
            try {
                // Check SHA
                String currentSha1 = new String(Files.readAllBytes(JIPipeLauncherCommons.getInstance().getUpdaterJarSha1Path()), StandardCharsets.UTF_8);
                String wantedSha1 = installerDownload.getSha1();

                if(!JIPipeLauncherCommons.getInstance().sha1Equals(currentSha1, wantedSha1)) {
                    getProgressInfo().log("SHA1 difference '" + currentSha1 + "' <> '" + wantedSha1 + "'");
                    needsUpdate = true;
                }
            }
            catch (IOException e) {
                e.printStackTrace();
                getProgressInfo().log("Error while checking SHA1");
                needsUpdate = true;
            }
        }

        if(!needsUpdate) {
            getProgressInfo().log("No update required");
            return;
        }

        // Create directories
        PathUtils.ensureParentDirectoriesExist(targetFile);

        {
            JIPipeInstanceDownloadResult downloadResult = installerDownload.download(getProgressInfo());

            // Check the download result
            if(!Files.exists(downloadResult.getOutputFile()) || downloadResult.getOutputFile().toFile().length() <= 0) {
                throw new RuntimeException("Downloaded file seems to be invalid!");
            }

            // Backup the old updater
            Path backupFile = targetFile.getParent().resolve(targetFile.getFileName() + ".backup");

            if(Files.exists(backupFile)) {
                try {
                    Files.delete(backupFile);
                } catch (IOException e) {
                    throw new RuntimeException(e);
                }
            }
            if(Files.exists(targetFile)) {
                try {
                    Files.copy(targetFile, backupFile);
                } catch (IOException e) {
                    throw new RuntimeException(e);
                }
            }

            // Delete old installer
            try {
                Files.deleteIfExists(targetFile);
            } catch (IOException e) {
                restoreBackup(backupFile, targetFile);
                throw new RuntimeException(e);
            }

            // Copy new installer
            try {
                Files.copy(downloadResult.getOutputFile(), targetFile);
            } catch (IOException e) {
                restoreBackup(backupFile, targetFile);
                throw new RuntimeException(e);
            }

            // Delete downloaded file
            try {
                Files.delete(downloadResult.getOutputFile());
            } catch (IOException e) {
                throw new RuntimeException(e);
            }
        }

        // Write new SHA1
        try {
            Files.write(JIPipeLauncherCommons.getInstance().getUpdaterJarSha1Path(),
                    installerDownload.getSha1().getBytes(StandardCharsets.UTF_8), StandardOpenOption.CREATE);
        } catch (IOException e) {
            throw new RuntimeException(e);
        }
    }

    private void restoreBackup(Path backupFile, Path targetFile) {
        if(Files.exists(backupFile)) {
            if(Files.exists(targetFile)) {
                try {
                    Files.delete(targetFile);
                } catch (IOException e) {
                    throw new RuntimeException(e);
                }

                try {
                    Files.copy(backupFile, targetFile);
                } catch (IOException e) {
                    throw new RuntimeException(e);
                }
            }
        }
    }
}
